//! Host-local write grants for a signed archive with a single readership.
//! Sender preflight prevents accidental publication. Each receiving client
//! must independently authorize deltas before using a restricted revision.
use super::*;
use crate::sync::{Action, Files, Generation, repository::Repository};

const INVALID_ACCESS: Error = Error::Sync("INVALID_ACCESS");

fn valid_rule(rule: &str) -> Result<()> {
    for component in rule.strip_prefix("file:").unwrap_or(rule).split('/') {
        selection::validate_name(component)?;
    }
    Ok(())
}

fn permits(rule: &str, path: &str) -> bool {
    if let Some(file) = rule.strip_prefix("file:") {
        file == path
    } else {
        path.strip_prefix(rule)
            .is_some_and(|tail| tail.starts_with('/'))
    }
}

fn check_delta(allowed: &[String], before: &Files, after: &Files) -> Result<()> {
    for name in before.keys().chain(after.keys()) {
        if before.get(name) == after.get(name) {
            continue;
        }
        for component in name.split('/') {
            selection::validate_name(component)?;
        }
        if !allowed.iter().any(|rule| permits(rule, name)) {
            return fail("WRITE_DENIED");
        }
    }
    Ok(())
}

impl Policy {
    pub(in crate::sync) fn has_limits(&self) -> bool {
        !self.write_limits.is_empty()
    }

    pub(super) fn validate_limits(&self) -> Result<()> {
        for (key, paths) in &self.write_limits {
            if !self.trusted.contains(key) || paths.len() > 256 {
                return Err(INVALID_ACCESS);
            }
            for path in paths {
                valid_rule(path)?;
            }
        }
        Ok(())
    }

    pub(in crate::sync) fn check_local_access(
        &self,
        repo: &Repository,
        id: &str,
        base: Option<&str>,
        live: &Files,
    ) -> Result<()> {
        if let Some(paths) = self.write_limits.get(&self.public_key) {
            let previous = base
                .map(|commit| repo.load(commit, id))
                .transpose()?
                .unwrap_or_default();
            check_delta(paths, &previous, live)?;
        }
        Ok(())
    }

    pub(in crate::sync) fn check_publication(
        &self,
        repo: &Repository,
        id: &str,
        item: &Revision,
    ) -> Result<()> {
        if self.write_limits.contains_key(&self.public_key) {
            self.check_local_access(
                repo,
                id,
                item.previous.as_deref(),
                &repo.load(&item.commit, id)?,
            )?;
        }
        Ok(())
    }

    // The pinned prefix was approved under the previous policy. For later
    // revisions compare actual snapshots, including deletions, at every step.
    pub(in crate::sync) fn check_history_access(
        &self,
        store: &Store,
        generation: &Generation,
        history: &[Revision],
    ) -> Result<()> {
        if self.write_limits.is_empty() {
            return Ok(());
        }
        let limited = |item: &Revision| {
            item.proof
                .as_ref()
                .and_then(|p| self.write_limits.get(&p.signer))
        };
        let suffix = history.get(self.pinned..).ok_or(INVALID)?;
        if !suffix.iter().any(|item| limited(item).is_some()) {
            return Ok(());
        }
        let profile = Profile::load()?;
        if profile.signing.as_ref() != Some(self)
            || profile.id != store.id
            || (profile.client(None)?.target != store.path
                && !super::super::connector::permits_staging(&profile, store.path))
        {
            return fail("PROFILE_CHANGED");
        }
        // A completed apply records the receipt of the entire accepted
        // prefix. Reuse it only after matching the signed chain again.
        let accepted = if let Some(journal) = profile.client(None)?.local_journal()? {
            journal.check(history)?;
            self.pinned.max(journal.verified())
        } else {
            self.pinned
        };
        let suffix = history.get(accepted..).ok_or(INVALID)?;
        if !suffix.iter().any(|item| limited(item).is_some()) {
            return Ok(());
        }
        let state = selection::project_directory(&profile.state)?;
        separate(&state, store.path)?;
        separate(&state, &profile.project)?;
        let scratch = crate::sync::repository::Scratch(tempfile::tempdir_in(state)?);
        let repo = Repository::new(scratch.path());
        repo.init()?;
        store.download(generation, &repo, history, 0)?;
        for item in suffix {
            let Some(paths) = limited(item) else {
                continue;
            };
            if paths.is_empty() {
                return fail("WRITE_DENIED");
            }
            let before = item
                .previous
                .as_ref()
                .map(|commit| repo.load(commit, store.id))
                .transpose()?
                .unwrap_or_default();
            check_delta(paths, &before, &repo.load(&item.commit, store.id)?)?;
        }
        Ok(())
    }
}

impl Profile {
    pub fn access_report(&self) -> Result<Value> {
        let p = self.signing.as_ref().ok_or(BAD)?;
        let writers = p
            .trusted
            .iter()
            .map(|key| {
                let write = p
                    .write_limits
                    .get(key)
                    .map(|paths| json!(paths))
                    .unwrap_or(json!("entire_selection"));
                json!({"public_key":key,"write":write,"local":key==&p.public_key})
            })
            .collect::<Vec<_>>();
        Ok(
            json!({"project":self.id,"archive":p.archive,"read":"entire_archive","devices":writers,
            "policy":"local","checkpoint":p.pinned,"checkpoint_head":p.head}),
        )
    }

    pub fn set_access(
        &mut self,
        key: &str,
        mode: &str,
        paths: &[&str],
        expect: Option<&str>,
    ) -> Result<Value> {
        if self.require_uac || self.signing.is_none() {
            return Err(INVALID_ACCESS);
        }
        public(key)?;
        if !matches!((mode, paths), ("read-only", []) | ("write", [_, ..])) || paths.len() > 256 {
            return Err(INVALID_ACCESS);
        }
        let _lock = self.lock_settings()?;
        let (revision, head) = self.verified_receipt()?;
        let client = self.client(None)?;
        let journal = client
            .local_journal()?
            .ok_or(Error::Sync("VERIFIED_HISTORY_REQUIRED"))?;
        if journal.applied != revision
            || !journal.pending.is_empty()
            || journal.applying.is_some()
            || journal.conflict.is_some()
            || journal.recheck.is_some()
        {
            return fail("PENDING_WORK");
        }
        let selected = self.selected_status()?;
        if selected.selection != crate::Selection::Ready {
            return fail("SELECTION_REQUIRED");
        }
        if client.execute_configured(Action::Status)?.local_changed {
            return fail("LOCAL_CHANGES");
        }
        let mut allowed = Vec::<String>::new();
        for path in paths {
            valid_rule(path)?;
            if let Some(file) = path.strip_prefix("file:") {
                if !selected.files.iter().any(|f| f.path == file) {
                    return Err(INVALID_ACCESS);
                }
            } else {
                if !self
                    .roots
                    .iter()
                    .any(|root| root == path || permits(root, path))
                {
                    return Err(INVALID_ACCESS);
                }
                if !selection::plan_roots(
                    &self.project,
                    &[path],
                    self.rules.as_deref(),
                    self.includes_nested(),
                )?
                .is_empty()
                {
                    return Err(INVALID_ACCESS);
                }
            }
            if allowed.iter().any(|previous| {
                previous == path
                    || permits(previous, path.strip_prefix("file:").unwrap_or(path))
                    || permits(path, previous.strip_prefix("file:").unwrap_or(previous))
            }) {
                return Err(INVALID_ACCESS);
            }
            allowed.push(path.to_string());
        }
        let token = digest(&encode(&(
            "access-v1",
            &self,
            key,
            &allowed,
            revision,
            &head,
            selected.fingerprint(),
        ))?);
        let mut report = json!({"project":self.id,"archive":self.signing.as_ref().ok_or(BAD)?.archive,
            "revision":revision,"head":head,"public_key":key,"read":"entire_archive",
            "write":allowed,"applied":false,"expect":token,"policy":"local"});
        if let Some(expected) = expect {
            if token != expected
                || self.verified_receipt()? != (revision, head.clone())
                || self.selected_status()?.fingerprint() != selected.fingerprint()
            {
                return fail("ACCESS_CHANGED");
            }
            let p = self.signing.as_mut().ok_or(BAD)?;
            let before = json!(p);
            p.trusted.insert(key.to_string());
            p.write_limits.insert(key.to_string(), allowed);
            p.pinned = revision;
            p.head = head;
            p.validate()?;
            self.persist(true)?;
            self.record_change("access.set", before, json!(self.signing))?;
            report["applied"] = json!(true);
        }
        Ok(report)
    }
}
