//! Synchronization over file targets with a host-local signing policy.
pub mod approval;
pub mod config;
mod files;
mod history;
pub use history::{HistoryEntry, HistoryQuery, TimeField};
mod push;
mod repository;
mod restart;
mod store;
mod upload;
#[cfg(any(windows, target_os = "linux"))]
mod wsl;
#[cfg(windows)]
#[doc(hidden)]
pub use wsl::receive as receive_wsl_publication;

use crate::{Error, selection};
use repository::Repository;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use store::{Generation, Revision, Store, encode, read, save};

type Result<T> = std::result::Result<T, Error>;
type Files = BTreeMap<String, Vec<u8>>;
const INVALID: Error = Error::Sync("INVALID_HISTORY");
const MODE: &str = "UNSIGNED_PLAINTEXT";
fn protection_mode(signed: bool, encrypted: bool) -> &'static str {
    match (signed, encrypted) {
        (false, false) => MODE,
        (true, false) => "SIGNED_PLAINTEXT",
        (false, true) => "UNSIGNED_ENCRYPTED",
        (true, true) => "SIGNED_ENCRYPTED",
    }
}
fn fail<T>(msg: &'static str) -> Result<T> {
    Err(Error::Sync(msg))
}
fn digest(data: &[u8]) -> String {
    selection::hex_digest(Sha256::new().chain_update(data))
}

pub enum Action<'a> {
    Restart,
    Adopt(Decision, &'a str),
    Status,
    Sync,
    Pull,
    Resolve(&'a str),
    Restore(Option<usize>),
    Push {
        remote: &'a str,
        branches: Vec<&'a str>,
    },
}

#[derive(Clone, Copy)]
pub enum Decision {
    Pull,
    Sync,
    Push,
}

pub struct Client<'a> {
    pub encryption: Option<&'a config::Encryption>,
    pub signing: Option<&'a config::Policy>,
    pub id: &'a str,
    pub project: &'a Path,
    pub roots: Vec<&'a str>,
    pub rules: Option<&'a Path>,
    pub nested_ignore: bool,
    pub state: &'a Path,
    pub target: &'a Path,
}

#[derive(Serialize)]
pub struct Report {
    pub schema_version: u32,
    pub version: &'static str,
    pub mode: &'static str,
    pub remote: &'static str,
    pub revision: Option<usize>,
    pub applied: usize,
    pub pending: usize,
    pub conflict: Option<String>,
    pub local_changed: bool,
    pub product_push: Option<&'static str>,
    pub missed_capture: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub saves: Vec<config::SaveOutcome>,
}

#[derive(Serialize, Default)]
pub struct Changes {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Pending {
    commit: String,
    events: Vec<push::Event>,
    reviewed: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Apply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    revision: usize,
    commit: String,
    receipt: String,
}

fn receipt(history: &[Revision]) -> Result<String> {
    Ok(digest(&encode(&history)?))
}

#[derive(Serialize, Deserialize)]
struct Journal {
    // Loaded from the local profile, including when restoring an older
    // revision. Never let a journal update lower the migration checkpoint.
    #[serde(skip)]
    unsigned_origin: Option<(usize, String)>,
    #[serde(default)]
    generation: Generation,
    project: String,
    scope: String,
    applied: usize,
    // Re-import from zero after a local reset. Keep the last verified
    // receipt and common ancestor until that re-import has succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recheck: Option<usize>,
    base: Option<String>,
    pending: Vec<Pending>,
    known: Vec<push::Event>,
    receipt: String,
    conflict: Option<String>,
    applying: Option<Apply>,
}

impl Journal {
    fn empty(id: &str, scope: String, generation: Generation) -> Result<Self> {
        Ok(Self {
            unsigned_origin: None,
            generation,
            project: id.into(),
            scope,
            applied: 0,
            recheck: None,
            base: None,
            pending: Vec::new(),
            known: Vec::new(),
            receipt: receipt(&[])?,
            conflict: None,
            applying: None,
        })
    }

    fn verified(&self) -> usize {
        self.recheck.unwrap_or(self.applied)
    }

    fn check(&self, history: &[Revision]) -> Result<()> {
        if let Some(origin) = &self.unsigned_origin {
            check_origin(origin, history)?;
        }
        let n = self.verified();
        if n > history.len()
            || receipt(&history[..n])? != self.receipt
            || (n > 0 && self.base.as_ref() != Some(&history[n - 1].commit))
        {
            return fail("DIVERGED_HISTORY");
        }
        Ok(())
    }

    fn finish(&mut self, commit: Option<String>, count: usize, receipt: String) {
        self.base = commit;
        self.applied = count;
        self.recheck = None;
        self.receipt = receipt;
        self.pending.clear();
        self.applying = None;
        self.conflict = None;
    }

    fn record(&self, path: &Path) -> Result<()> {
        save(path, &encode(self)?, true)?;
        Ok(())
    }

    fn last(&self) -> Option<&str> {
        self.pending
            .last()
            .map(|p| p.commit.as_str())
            .or(self.base.as_deref())
    }
}

fn target_path(path: &Path, id: &str) -> Result<PathBuf> {
    validate_id(id)?;
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(Error::UnsafePath);
    }
    Ok(std::path::absolute(path)?)
}

fn validate_id(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
    {
        return fail("INVALID_ID");
    }
    Ok(())
}

/// Initialize only a dedicated, existing, empty directory. Never create a
/// missing mount point or silently reinitialize a disconnected target.
pub fn init(path: &Path, id: &str) -> Result<()> {
    Store {
        encryption: None,
        signing: None,
        path: &target_path(path, id)?,
        id,
    }
    .init()
}

fn separate(a: &Path, b: &Path) -> Result<()> {
    let a = a.to_str().ok_or(Error::UnsafePath)?.to_lowercase();
    let b = b.to_str().ok_or(Error::UnsafePath)?.to_lowercase();
    if Path::new(&a).starts_with(&b) || Path::new(&b).starts_with(&a) {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

fn check_origin((n, head): &(usize, String), history: &[Revision]) -> Result<()> {
    if *n == 0 || history.len() < *n || receipt(&history[..*n])? != *head {
        return fail("DIVERGED_HISTORY");
    }
    Ok(())
}

fn check_fresh_state(state: &Path, signed: bool) -> Result<()> {
    for entry in fs::read_dir(state)? {
        let entry = entry?;
        if entry.file_name() == "client.lock" {
            continue;
        }
        if signed && entry.file_name() == "signing" {
            selection::directory(&entry.path())?;
            continue;
        }
        return fail("STATE_NOT_EMPTY");
    }
    Ok(())
}

fn lock_client(state: &Path) -> Result<fs::File> {
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(state.join("client.lock"))?;
    lock.try_lock().map_err(|_| Error::Sync("CLIENT_BUSY"))?;
    Ok(lock)
}

impl Client<'_> {
    fn local_journal(&self) -> Result<Option<Journal>> {
        let project = selection::project_directory(self.project)?;
        let state = selection::project_directory(self.state)?;
        separate(&state, &project)?;
        let path = state.join("journal.json");
        if !path.try_exists()? {
            return Ok(None);
        }
        let journal: Journal = serde_json::from_slice(&read(&path)?).map_err(|_| INVALID)?;
        if journal.project != self.id || journal.scope != self.scope()? {
            return fail("SCOPE_CHANGED");
        }
        selection::directory(&state.join("history.git"))?;
        Ok(Some(journal))
    }

    /// Compare local paths and bytes to the last applied snapshot, even offline.
    pub fn diff(&self) -> Result<Changes> {
        let live = files::snapshot(self.project, &self.roots, self.rules, self.nested_ignore)?;
        let old = match self.local_journal()?.and_then(|j| j.base) {
            Some(id) => Repository::new(&self.state.join("history.git")).load(&id, self.id)?,
            None => Files::new(),
        };
        Ok(Changes::between(old, &live))
    }

    fn checked_timeline(&self) -> Result<(Generation, Vec<Revision>)> {
        let journal = self.local_journal()?;
        let store = Store {
            encryption: self.encryption,
            signing: self.signing,
            path: self.target,
            id: self.id,
        };
        let (generation, history) = store.timeline(&self.scope()?)?;
        if let Some(journal) = &journal {
            generation.require(&journal.generation, &history)?;
            journal.check(&history)?;
        }
        config::connector::check_backup_history(self, journal.as_ref(), &history)?;
        Ok((generation, history))
    }

    pub fn doctor(&self) -> Result<Report> {
        self.doctor_inner(false)
    }

    pub fn doctor_configured(&self) -> Result<Report> {
        self.doctor_inner(true)
    }

    fn doctor_inner(&self, configured: bool) -> Result<Report> {
        if !std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_ok_and(|r| r.status.success())
        {
            return fail("GIT_UNAVAILABLE");
        }
        let report = self.execute_inner(Action::Status, false, configured)?;
        if report.remote == "OFFLINE" {
            return fail("OFFLINE");
        }
        Ok(report)
    }

    fn scope(&self) -> Result<String> {
        self.scope_for(read(&self.project.join(".syncignore"))?)
    }

    fn scope_for(&self, policy: Vec<u8>) -> Result<String> {
        let mut roots = self.roots.clone();
        roots.sort_unstable();
        roots.dedup();
        let rules = self.rules.map(selection::local_rules).transpose()?;
        if let Some(encryption) = self.encryption {
            return Ok(digest(&encode(&(
                "encrypted-selection-v1",
                encryption.fingerprint()?,
                self.nested_ignore,
                roots,
                policy,
                rules,
            ))?));
        }
        if self.nested_ignore {
            return Ok(digest(&encode(&(
                "nested-ignore-v1",
                roots,
                policy,
                rules,
            ))?));
        }
        Ok(digest(&encode(&(roots, policy, rules))?))
    }

    pub fn execute(&self, action: Action<'_>) -> Result<Report> {
        self.execute_inner(action, false, false)
    }

    pub fn execute_configured(&self, action: Action<'_>) -> Result<Report> {
        self.execute_inner(action, false, true)
    }

    /// MCP may only perform an ordinary transfer. Check pending effects under
    /// the same client lock as the transfer, before any helper or journal write.
    #[cfg(feature = "mcp")]
    pub fn execute_mcp(&self, action: Action<'_>) -> Result<Report> {
        if !matches!(action, Action::Status | Action::Sync | Action::Pull) {
            return fail("CLI_REQUIRED");
        }
        self.execute_inner(action, true, true)
    }

    fn execute_inner(&self, action: Action<'_>, mcp: bool, configured: bool) -> Result<Report> {
        if let Some(policy) = self.encryption {
            policy.check_identity()?;
        }
        let target = target_path(self.target, self.id)?;
        let state = selection::project_directory(self.state)?;
        let project = selection::project_directory(self.project)?;
        separate(&state, &project)?;
        separate(&state, &target)?;
        separate(&project, &target)?;
        let store = Store {
            encryption: self.encryption,
            signing: self.signing,
            path: &target,
            id: self.id,
        };
        let path = state.join("journal.json");
        if self.encryption.is_some() && matches!(action, Action::Restart | Action::Adopt(..)) {
            return fail("ENCRYPTED_OPERATION_UNSUPPORTED");
        }
        if self.signing.is_some() && matches!(action, Action::Restart | Action::Adopt(..)) {
            return fail("SIGNED_OPERATION_UNSUPPORTED");
        }
        let repo_dir = state.join("history.git");
        let mut repo = Repository::new(&repo_dir);
        let status = matches!(action, Action::Status);
        let protected = config::Profile::protected_client(self)?;
        if let Some(profile) = &protected {
            let operation = match &action {
                Action::Status | Action::Sync | Action::Pull => None,
                Action::Restart => Some("init --dangerous-reinit"),
                Action::Adopt(Decision::Pull, _) => Some("pull --force"),
                Action::Adopt(Decision::Push, _) => Some("push --force"),
                Action::Adopt(Decision::Sync, _) => Some("sync --force"),
                Action::Restore(_) => Some("restore"),
                Action::Resolve(_) => Some("resolve --reviewed"),
                Action::Push { .. } => Some("product Git push"),
            };
            if let Some(op) = operation {
                approval::authorize(profile, op)?;
            }
        }
        let mut save_profile = None;
        let mut unsigned_origin = None;
        let lock = if !status {
            if !path.try_exists()? {
                check_fresh_state(&state, self.signing.is_some())?;
            }
            let guard = lock_client(&state)?;
            config::check_cutover(&state)?;
            Some(guard)
        } else {
            None
        };
        // Revalidate even a read-only request from a long-lived client.
        // Registration may have made a connection helper mandatory.
        if configured {
            let active = config::Profile::load()?;
            if active.project != project
                || active.state != state
                || active.encryption.as_ref() != self.encryption
                || active.signing.as_ref() != self.signing
                || active.client(None)?.target != target
                || active.includes_nested() != self.nested_ignore
                || active.rules.as_deref() != self.rules
                || active.id != self.id
                || active.roots != self.roots
            {
                return fail("PROFILE_CHANGED");
            }
            repo.author = active.author.clone();
            unsigned_origin = active.unsigned_origin.clone();
            if matches!(action, Action::Sync | Action::Pull | Action::Push { .. }) {
                save_profile = Some(active);
            }
        } else if protected.is_none() {
            config::Profile::check_explicit(&project)?;
        }
        let live = files::snapshot(&project, &self.roots, self.rules, self.nested_ignore)?;
        let scope = self.scope()?;
        let mut journal: Journal = if let Some(j) = self.local_journal()? {
            if mcp
                && !status
                && (j.recheck.is_some()
                    || j.applying.as_ref().is_some_and(|a| a.before.is_some())
                    || j.pending.iter().any(|p| p.reviewed.is_some()))
            {
                return fail("CLI_REQUIRED");
            }
            if mcp && !status && j.conflict.is_some() {
                return fail("CONFLICT");
            }
            if matches!(action, Action::Sync | Action::Pull)
                && let Some(profile) = &protected
                && (j.applying.as_ref().is_some_and(|a| a.before.is_some())
                    || j.pending.iter().any(|p| p.reviewed.is_some()))
            {
                approval::authorize(profile, "resume protected apply")?;
            }
            j
        } else {
            if matches!(action, Action::Restart | Action::Adopt(..)) {
                return fail("ESTABLISHED_CLIENT_REQUIRED");
            }
            let generation = match store.timeline(&scope) {
                Ok((generation, _)) => generation,
                Err(Error::Io(_)) => Generation::default(),
                Err(e) => return Err(e),
            };
            if mcp && !status && (generation.slot != 0 || generation.lineage.is_some()) {
                return fail("CLI_REQUIRED");
            }
            if !status
                && generation.lineage.is_some()
                && (!live.is_empty() || !matches!(action, Action::Pull | Action::Restore(..)))
            {
                return fail("FRESH_RESTORE_REQUIRED");
            }
            let j = Journal::empty(self.id, scope, generation)?;
            if !status {
                fs::create_dir(&repo_dir)?;
                repo.init()?;
                j.record(&path)?;
            }
            j
        };
        journal.unsigned_origin = unsigned_origin;
        if matches!(action, Action::Restart | Action::Adopt(..)) {
            if journal.unsigned_origin.is_some() {
                return fail("PROTECTION_TRANSITION_UNSUPPORTED");
            }
            return self.restart(action, &store, &repo, &mut journal, &live, &path);
        }
        // A connected peer must choose before any local capture or product push.
        // Leave the normal offline queue available when storage is unreachable.
        if !status {
            match store.timeline(&journal.scope) {
                Ok((generation, history)) => {
                    generation.require(&journal.generation, &history)?;
                    if self.signing.is_some() || self.encryption.is_some() {
                        journal.check(&history)?;
                    }
                }
                Err(Error::Io(_)) => (),
                Err(e) if self.signing.is_some() || self.encryption.is_some() => return Err(e),
                Err(_) => (),
            }
        }
        let changed = match journal.base.as_deref() {
            Some(base) => repo.load(base, self.id)? != live,
            None => !live.is_empty(),
        };
        if matches!(action, Action::Pull)
            && (changed
                || !journal.pending.is_empty()
                || journal.applying.is_some()
                || journal.conflict.is_some())
        {
            return fail("LOCAL_CHANGES");
        }
        let mut report = Report {
            schema_version: 1,
            version: env!("CARGO_PKG_VERSION"),
            mode: protection_mode(self.signing.is_some(), self.encryption.is_some()),
            remote: "OFFLINE",
            revision: None,
            applied: journal.applied,
            pending: journal.pending.len(),
            conflict: journal.conflict.clone(),
            local_changed: changed,
            product_push: None,
            missed_capture: false,
            saves: Vec::new(),
        };
        if status {
            match store.history(&journal.scope, &journal.generation) {
                Ok(history) => {
                    journal.check(&history)?;
                    config::connector::check_backup_history(self, Some(&journal), &history)?;
                    store.verify(&journal.generation, &history)?;
                    report.revision = Some(history.len());
                    report.remote = if journal.applying.is_some() {
                        "APPLY_PENDING"
                    } else if journal.conflict.is_some() {
                        "CONFLICT"
                    } else if report.pending > 0 {
                        "PENDING"
                    } else if journal.recheck.is_some() {
                        "RECHECK_REQUIRED"
                    } else if journal.applied < history.len() {
                        "REMOTE_CHANGED"
                    } else if changed {
                        "LOCAL_CHANGED"
                    } else {
                        "UP_TO_DATE"
                    };
                }
                Err(Error::Io(_)) => {}
                Err(e) => return Err(e),
            }
            return Ok(report);
        }
        if journal.applying.is_some() {
            if !matches!(action, Action::Sync) {
                return fail("APPLY_PENDING");
            }
            self.resume_apply(&repo, &mut journal, &live, &path)?;
            report.remote = "APPLY_RECOVERED";
            report.applied = journal.applied;
            report.revision = Some(journal.applied);
            report.pending = 0;
            report.local_changed = false;
            report.conflict = None;
            return Ok(report);
        }
        let reviewed = if let Action::Resolve(expected) = action {
            if journal.conflict.as_deref() != Some(expected) {
                return fail("REVIEW_REQUIRED");
            }
            Some(expected.to_owned())
        } else {
            None
        };
        let restore = if let Action::Restore(revision) = action {
            if !live.is_empty() || journal.verified() != 0 || !journal.pending.is_empty() {
                return fail("RESTORE_REQUIRES_EMPTY_CLIENT");
            }
            Some(revision)
        } else {
            None
        };
        let mut partial = false;
        let publishing = restore.is_none() && !matches!(action, Action::Pull);
        if publishing {
            // A lost connector reply can leave the reviewed snapshot queued
            // even though its merge was committed. Reuse that exact source.
            let retry_review = config::connector::is_active()
                && reviewed.is_some()
                && journal
                    .pending
                    .last()
                    .is_some_and(|pending| pending.reviewed == reviewed);
            if let Some(expected) = &reviewed
                && !retry_review
            {
                let history = store.history(&journal.scope, &journal.generation)?;
                journal.check(&history)?;
                if history.last().map(|r| &r.commit) != Some(expected) {
                    if !history.iter().any(|r| &r.commit == expected) {
                        return fail("DIVERGED_HISTORY");
                    }
                    // Refresh only the conflict. A stale decision must not
                    // enter the pending chain or replace its queued events.
                    store.download(&journal.generation, &repo, &history, journal.applied)?;
                    journal.conflict = history.last().map(|r| r.commit.clone());
                    journal.record(&path)?;
                    return fail("CONFLICT");
                }
            }
            if let Some(policy) = self.signing {
                // A conflict records the authenticated, imported remote commit.
                // The reviewed selection replaces that snapshot, not the old
                // local base. Check its delta before replacing pending work.
                let parent = reviewed.as_deref().or(journal.base.as_deref());
                policy.check_local_access(&repo, self.id, parent, &live)?;
            }
            let last = journal.last();
            let capture = match last {
                Some(commit) => repo.load(commit, self.id)? != live,
                None => !live.is_empty(),
            };
            if retry_review && capture {
                return fail("SOURCE_CHANGED");
            }
            let candidate = if !retry_review && (capture || reviewed.is_some()) {
                Some(repo.capture(&live, &last.into_iter().collect::<Vec<_>>(), self.id)?)
            } else {
                None
            };
            let mut events = vec![];
            if let Action::Push { remote, branches } = action {
                let outcome = push::run(&project, remote, &branches, &journal.known)?;
                report.missed_capture = outcome.missed;
                events = outcome.events;
                if events.is_empty() {
                    report.product_push = Some("UNCHANGED");
                    report.remote = "UNKNOWN";
                    report.revision = store
                        .history(&journal.scope, &journal.generation)
                        .ok()
                        .map(|r| r.len());
                    return Ok(report);
                }
                partial = outcome.partial;
                report.product_push = Some(if partial { "PARTIAL" } else { "SUCCEEDED" });
                journal.known.extend(events.clone());
            }
            if let Some(commit) = candidate {
                if let Some(tip) = reviewed.as_deref() {
                    config::connector::check_reviewed_capture(self, &repo, &live, &commit, tip)?;
                    // The reviewed snapshot descends from the last pending commit.
                    // The merge commit will also retain the reviewed remote parent.
                    events = journal.pending.drain(..).flat_map(|p| p.events).collect();
                }
                journal.pending.push(Pending {
                    commit,
                    events,
                    reviewed,
                });
            }
            journal.record(&path).map_err(|e| {
                if report.product_push.is_some() {
                    Error::Sync("PUSH_SUCCEEDED_JOURNAL_FAILED")
                } else {
                    e
                }
            })?;
        }
        let result = self.transfer(&store, &repo, &mut journal, &live, &path, restore);
        if publishing && result.is_ok() {
            // Still holding client.lock. Cleanup must never turn a verified sync into a failure.
            upload::recover(&state, &store);
        }
        if partial {
            return fail(if result.is_ok() {
                "PARTIAL_PUSH_BACKUP_VERIFIED"
            } else {
                "PARTIAL_PUSH_BACKUP_PENDING"
            });
        }
        if report.product_push.is_some() && result.is_err() {
            return fail("PUSH_SUCCEEDED_BACKUP_PENDING");
        }
        result?;
        // Keep the client lock through the local save. Its outcome is
        // independent of the already verified transfer.
        if let Some(profile) = save_profile {
            report.saves = profile.save_after_sync(&repo, journal.base.as_deref());
        }
        drop(lock);
        report.applied = journal.applied;
        report.pending = 0;
        report.conflict = None;
        report.local_changed = false;
        report.revision = Some(journal.applied);
        report.remote = if restore.is_some() {
            "RESTORED"
        } else {
            "VERIFIED"
        };
        Ok(report)
    }

    // A crash between file replacements must never be treated as a new edit.
    // Before resuming, every path must still match one of the recorded states.
    fn resume_apply(
        &self,
        repo: &Repository,
        journal: &mut Journal,
        live: &Files,
        path: &Path,
    ) -> Result<()> {
        let apply = journal.applying.as_ref().ok_or(INVALID)?;
        if config::connector::backup_active() {
            return fail("BACKUP_TARGET_ADVANCED");
        }
        let after = repo.load(&apply.commit, self.id)?;
        if self.signing.is_some() || self.encryption.is_some() || config::connector::is_active() {
            let (generation, history) = self.checked_timeline()?;
            let prefix = history.get(..apply.revision).ok_or(INVALID)?;
            // Pulling an empty generation records a private empty snapshot
            // for crash recovery. Like a nonempty prefix, that approved r0
            // remains valid if a peer appends in the same generation.
            let matches_tip = match prefix.last() {
                Some(item) => item.commit == apply.commit,
                None => {
                    self.signing.is_none()
                        && self.encryption.is_none()
                        && generation.slot != 0
                        && apply.before.is_some()
                        && after.is_empty()
                }
            };
            if receipt(prefix)? != apply.receipt || !matches_tip {
                return fail("DIVERGED_HISTORY");
            }
            Store {
                path: self.target,
                id: self.id,
                encryption: self.encryption,
                signing: self.signing,
            }
            .verify(&generation, prefix)?;
        }
        let before = match apply.before.as_deref().or_else(|| journal.last()) {
            Some(id) => repo.load(id, self.id)?,
            None => Files::new(),
        };
        for name in live.keys().chain(before.keys()).chain(after.keys()) {
            if live.get(name) != before.get(name) && live.get(name) != after.get(name) {
                return fail("SOURCE_CHANGED");
            }
        }
        files::validate(
            self.state,
            self.project,
            &self.roots,
            self.rules,
            self.nested_ignore,
            &after,
        )?;
        config::connector::recheck(self.target, self.id)?;
        files::apply(self.project, live, &after)?;
        if files::snapshot(self.project, &self.roots, self.rules, self.nested_ignore)? != after {
            return fail("APPLY_INCOMPLETE");
        }
        config::connector::recheck_after_apply(self.target, self.id)?;
        journal.finish(
            (apply.revision != 0).then(|| apply.commit.clone()),
            apply.revision,
            apply.receipt.clone(),
        );
        journal.record(path)
    }

    fn transfer(
        &self,
        store: &Store,
        repo: &Repository,
        journal: &mut Journal,
        live: &Files,
        path: &Path,
        restore: Option<Option<usize>>,
    ) -> Result<()> {
        for _ in 0..8 {
            let mut history = store.history(&journal.scope, &journal.generation)?;
            journal.check(&history)?;
            // Backup clients may recognize their own lost acknowledgements.
            // They never reconcile another writer into the working directory.
            config::connector::check_backup_history(self, Some(journal), &history)?;
            if let Some(revision) = restore {
                let n = revision.unwrap_or(history.len());
                if n == 0 || n > history.len() {
                    return fail("UNKNOWN_REVISION");
                }
                history.truncate(n);
            }
            store.download(&journal.generation, repo, &history, journal.applied)?;
            let mut tip = history.last().map(|item| item.commit.clone());
            let mut remote = match &tip {
                Some(commit) => repo.load(commit, self.id)?,
                None => Files::new(),
            };
            let mut base = journal.base.as_deref();
            let mut retry = false;
            for pending in &journal.pending {
                let local = repo.load(&pending.commit, self.id)?;
                let sent = history
                    .iter()
                    .skip(journal.verified())
                    .find(|r| r.source == pending.commit);
                if let (Some(item), Some(reviewed)) = (sent, &pending.reviewed)
                    && config::connector::is_active()
                    && (item.previous.as_ref() != Some(reviewed)
                        || repo.load(&item.commit, self.id)? != local
                        || self.signing.is_some_and(|policy| {
                            item.proof
                                .as_ref()
                                .is_none_or(|proof| proof.signer != policy.public_key)
                        }))
                {
                    return fail("DIVERGED_HISTORY");
                }
                if sent.is_none() && (local != remote || pending.reviewed.is_some()) {
                    let result = if let Some(reviewed) = &pending.reviewed {
                        if tip.as_ref() == Some(reviewed) {
                            Ok(local.clone())
                        } else {
                            fail("CONFLICT")
                        }
                    } else if tip.as_deref() == base {
                        Ok(local.clone())
                    } else if let Some(parent) = base {
                        files::merge(self.state, &repo.load(parent, self.id)?, &local, &remote)
                    } else {
                        fail("CONFLICT")
                    };
                    if matches!(result, Err(Error::Sync("CONFLICT"))) {
                        journal.conflict = tip.clone();
                        journal.record(path)?;
                    }
                    let merged = result?;
                    if merged != remote {
                        files::validate(
                            self.state,
                            self.project,
                            &self.roots,
                            self.rules,
                            self.nested_ignore,
                            &merged,
                        )?;
                        let commit = if tip.as_deref() == base {
                            pending.commit.clone()
                        } else {
                            repo.capture(
                                &merged,
                                &[tip.as_deref().ok_or(INVALID)?, &pending.commit],
                                self.id,
                            )?
                        };
                        let mut item = Revision {
                            original: None,
                            proof: None,
                            schema: 2,
                            captured_at: None,
                            published_at: None,
                            mode: protection_mode(
                                self.signing.is_some(),
                                self.encryption.is_some(),
                            )
                            .into(),
                            project: self.id.into(),
                            scope: journal.scope.clone(),
                            revision: history.len() + 1,
                            previous: tip.clone(),
                            source: pending.commit.clone(),
                            commit: commit.clone(),
                            bundle_sha256: String::new(),
                            events: pending.events.clone(),
                        };
                        if !store.publish(&journal.generation, repo, &mut item, &history)? {
                            retry = true;
                            break;
                        }
                        tip = Some(commit);
                        history.push(item);
                        remote = merged;
                    }
                }
                base = Some(&pending.commit);
            }
            if retry {
                continue;
            }
            if restore.is_none()
                && receipt(&store.history(&journal.scope, &journal.generation)?)?
                    != receipt(&history)?
            {
                continue;
            }
            config::connector::recheck(store.path, store.id)?;
            if remote != *live {
                if config::connector::backup_active() {
                    return fail("BACKUP_TARGET_ADVANCED");
                }
                files::validate(
                    self.state,
                    self.project,
                    &self.roots,
                    self.rules,
                    self.nested_ignore,
                    &remote,
                )?;
                if files::snapshot(self.project, &self.roots, self.rules, self.nested_ignore)?
                    != *live
                {
                    return fail("SOURCE_CHANGED");
                }
                journal.applying = Some(Apply {
                    before: None,
                    commit: tip.ok_or(INVALID)?,
                    revision: history.len(),
                    receipt: receipt(&history)?,
                });
                journal.record(path)?;
                return self.resume_apply(repo, journal, live, path);
            }
            journal.finish(tip, history.len(), receipt(&history)?);
            return journal.record(path);
        }
        fail("TARGET_BUSY")
    }
}

impl Changes {
    pub fn deletion_warning(&self) -> Option<&'static str> {
        if self.deleted.is_empty() {
            None
        } else if self.added.is_empty() && self.modified.is_empty() {
            Some("DELETION_ONLY")
        } else {
            Some("DELETION_REVIEW")
        }
    }

    fn between(mut old: Files, live: &Files) -> Self {
        let mut changes = Self::default();
        for (name, data) in live {
            match old.remove(name) {
                Some(previous) if previous != *data => changes.modified.push(name.clone()),
                None => changes.added.push(name.clone()),
                _ => {}
            }
        }
        changes.deleted = old.into_keys().collect();
        changes
    }
}
