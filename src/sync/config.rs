//! Host-local bindings. Never take a destination or write authority from
//! files supplied by a checkout, the synchronization target or a Git remote.
mod audit;
mod clean;
pub mod connector;
mod encryption;
pub use encryption::Encryption;
mod identity;
mod inspection;
pub use identity::Identity;
mod migrate;
mod onboarding;
mod pending;
mod protection;
mod reseed;
mod saves;
mod signing;
pub use signing::Policy;
pub(crate) use signing::Proof;
mod upgrade;
pub use saves::SaveOutcome;
mod switch;
pub(super) use inspection::history_scratch;
pub use inspection::{Inspection, RevisionDetail};
pub use switch::SwitchReport;

use super::{
    Client, Error, Journal, Result, Store, approval, digest, fail, read, save, separate,
    target_path, validate_id,
};
use crate::selection;
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Remote {
    pub name: String,
    pub target: PathBuf,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) unsigned_origin: Option<(usize, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<connector::Connector>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    encryption_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encryption: Option<Encryption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing: Option<Policy>,
    schema: u32,
    pub project: PathBuf,
    pub id: String,
    pub roots: Vec<String>,
    pub state: PathBuf,
    pub rules: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nested_ignore: Option<bool>,
    pub remote: Option<Remote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    saves: Vec<saves::SaveRule>,
    pub format: String,
    #[serde(default, rename = "require_UAC")]
    pub require_uac: bool,
    #[serde(skip)]
    pub(super) policy_hash: Option<String>,
    #[serde(skip)]
    pub(super) author: Option<Identity>,
    #[serde(skip)]
    file: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InitMode {
    Ordinary,
    Protected,
    Force,
}

fn home() -> Result<PathBuf> {
    let path = if let Some(value) = env::var_os("MERGESYNC_HOME") {
        PathBuf::from(value)
    } else {
        #[cfg(windows)]
        let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
        #[cfg(not(windows))]
        let base = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|v| PathBuf::from(v).join(".local/state")));
        base.ok_or(Error::Sync("NO_CONFIG_HOME"))?.join("MergeSync")
    };
    if !path.is_absolute()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(Error::UnsafePath);
    }
    Ok(path)
}

fn binding(root: &Path, project: &Path) -> Result<PathBuf> {
    let key = project.to_str().ok_or(Error::UnsafePath)?;
    #[cfg(windows)]
    let key = key.to_lowercase();
    // Keep room for Git refs and staged file names on Windows. The full
    // checkout path is checked again on load, independently of this lookup key.
    Ok(root.join(&digest(key.as_bytes())[..24]).join("config.json"))
}

fn marker(dir: &Path, name: &str) -> Result<bool> {
    match fs::symlink_metadata(dir.join(name)) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn check_cutover(state: &Path) -> Result<()> {
    if marker(state, "reseed.pending")? {
        return fail("RESEED_PENDING");
    }
    if marker(state, "migrate.pending")? {
        return fail("MIGRATION_PENDING");
    }
    if marker(state, "switch.pending")? {
        return fail("SWITCH_PENDING");
    }
    Ok(())
}

fn discover(explicit: Option<&Path>, initializing: bool) -> Result<(PathBuf, PathBuf)> {
    let base = home()?;
    let cwd = selection::project_directory(explicit.unwrap_or(Path::new(".")))?;
    let mut markers = Vec::new();
    for dir in cwd.ancestors() {
        let file = binding(&base, dir)?;
        let bound = approval::active(dir)? || file.try_exists()?;
        if bound || explicit.is_some() || marker(dir, ".git")? {
            if !markers.is_empty() {
                if !bound {
                    return fail("NOT_CONFIGURED");
                }
                let parent = Profile::read_profile(dir.to_owned(), file.clone())?;
                if !parent.covers_markers(&markers)? {
                    return fail("NOT_CONFIGURED");
                }
            }
            return Ok((dir.to_owned(), file));
        }
        if marker(dir, ".syncignore")? {
            if initializing {
                return Ok((dir.to_owned(), file));
            }
            markers.push(dir.join(".syncignore"));
        }
    }
    if initializing {
        return Ok((cwd.clone(), binding(&base, &cwd)?));
    }
    fail("NOT_CONFIGURED")
}

fn check_parent(path: &Path) -> Result<()> {
    for parent in path.ancestors() {
        if parent.try_exists()? {
            selection::project_directory(parent)?;
            break;
        }
    }
    Ok(())
}

fn make_dir(path: &Path) -> Result<()> {
    check_parent(path)?;
    fs::create_dir_all(path)?;
    selection::project_directory(path)?;
    Ok(())
}

impl Profile {
    pub fn init(
        project: Option<&Path>,
        id: Option<&str>,
        state: Option<&Path>,
        roots: &[&str],
        rules: Option<&Path>,
        target: Option<&Path>,
        mode: InitMode,
    ) -> Result<Self> {
        let (project, file) =
            discover(project, true).map_err(|e| e.setup("discover", "profile"))?;
        if mode == InitMode::Force {
            let mut profile = Self::read_profile(project, file)?;
            profile.require_unsigned()?;
            approval::authorize(&profile, "init --force")?;
            let previous = selection::project_directory(&profile.state)?;
            let _lock = profile.lock_settings()?;
            let client = profile.client_for(&previous);
            let mut journal = client.local_journal()?;
            if let Some(j) = &journal {
                if !j.pending.is_empty() || j.applying.is_some() || j.conflict.is_some() {
                    return fail("PENDING_WORK");
                }
                let diff = client.diff()?;
                if !diff.added.is_empty() || !diff.modified.is_empty() || !diff.deleted.is_empty() {
                    return fail("LOCAL_CHANGES");
                }
            }
            if let Some(id) = id {
                validate_id(id)?;
                profile.id = id.into();
            }
            if let Some(path) = state {
                profile.state = std::path::absolute(path)?;
                separate(&profile.project, &profile.state)?;
            }
            if !roots.is_empty() {
                profile.roots = roots.iter().map(|s| s.to_string()).collect();
                profile.roots.sort();
                profile.roots.dedup();
            }
            if let Some(path) = rules {
                profile.rules = Some(std::path::absolute(path)?);
            }
            profile.check_selection()?;
            // A plain local recheck must work even when storage is offline.
            if target.is_some() || id.is_some() || profile.state != previous {
                let old = profile.remote.take();
                if let Some(path) = target.or_else(|| old.as_ref().map(|r| r.target.as_path())) {
                    let name = old.as_ref().map_or("origin", |r| r.name.as_str());
                    profile.set_remote(name, path, false)?;
                }
            }
            if profile.state != previous {
                make_dir(&profile.state)?;
                if fs::read_dir(&profile.state)?.next().is_some() {
                    return fail("STATE_NOT_EMPTY");
                }
            } else if let Some(j) = &mut journal
                && j.verified() > 0
            {
                j.recheck = Some(j.verified());
                j.applied = 0;
                j.record(&previous.join("journal.json"))?;
            }
            if id.is_some()
                || state.is_some()
                || rules.is_some()
                || !roots.is_empty()
                || target.is_some()
            {
                profile.persist(true)?;
            }
            return Ok(profile);
        }
        let mut profile = Self::new_profile(project, file, id, state, roots, rules, mode)?;
        if mode == InitMode::Ordinary {
            let missing = profile.plan_directories()?;
            selection::create_roots(&profile.project, &missing)
                .map_err(|e| e.setup("create", "selection"))?;
        }
        profile
            .check_selection()
            .map_err(|e| e.setup("scan", "selection"))?;
        if let Some(path) = target {
            profile
                .set_remote("origin", path, false)
                .map_err(|e| e.setup("verify", "archive"))?;
        }
        if profile.require_uac {
            approval::protect(&profile, "init --require-uac")?;
            profile.file = approval::path(&profile.project)?;
            profile.policy_hash = Some(digest(&read(&profile.file)?));
            make_dir(&profile.state)?;
            return Ok(profile);
        }
        make_dir(profile.file.parent().ok_or(Error::UnsafePath)?)
            .map_err(|e| e.setup("create", "profile"))?;
        make_dir(&profile.state).map_err(|e| e.setup("create", "state"))?;
        profile
            .persist(false)
            .map_err(|e| e.setup("save", "profile"))?;
        Ok(profile)
    }

    fn new_profile(
        project: PathBuf,
        file: PathBuf,
        id: Option<&str>,
        state: Option<&Path>,
        roots: &[&str],
        rules: Option<&Path>,
        mode: InitMode,
    ) -> Result<Self> {
        if file
            .try_exists()
            .map_err(|e| Error::from(e).setup("inspect", "profile"))?
            || approval::active(&project)?
        {
            return fail("ALREADY_CONFIGURED");
        }
        let parent = file.parent().ok_or(Error::UnsafePath)?;
        separate(&project, parent)?;
        if marker(parent, "identity.json")? || marker(parent, "audit.json")? {
            return fail("PROFILE_METADATA_EXISTS");
        }
        let id = id
            .or_else(|| project.file_name()?.to_str())
            .ok_or(Error::Sync("INVALID_ID"))?
            .to_owned();
        validate_id(&id)?;
        let state = match state {
            Some(path) => std::path::absolute(path)?,
            None => parent.join("state"),
        };
        separate(&project, &state)?;
        let mut profile = Self {
            unsigned_origin: None,
            connector: None,
            encryption_pending: false,
            encryption: None,
            signing: None,
            schema: 1,
            nested_ignore: None,
            id,
            project,
            state,
            file,
            roots: roots.iter().map(|s| s.to_string()).collect(),
            rules: rules.map(std::path::absolute).transpose()?,
            remote: None,
            saves: Vec::new(),
            format: "short".into(),
            require_uac: mode == InitMode::Protected,
            policy_hash: None,
            author: None,
        };
        profile.roots.sort();
        profile.roots.dedup();
        Ok(profile)
    }

    pub fn load() -> Result<Self> {
        let (project, file) = discover(None, false)?;
        Self::read_profile(project, file)
    }

    // Explicit paths must not bypass mandatory readiness on a bound checkout.
    // Only consult the exact project, never a containing project's profile.
    pub(super) fn check_explicit(project: &Path) -> Result<()> {
        let root = home()?;
        let normalized = project.components().collect::<PathBuf>();
        // Older profiles may have been initialized with a trailing separator.
        for path in [&normalized, &normalized.join("")] {
            let file = binding(&root, path)?;
            if file.try_exists()? {
                let active = Self::read_profile(project.to_path_buf(), file)?;
                active.require_connector()?;
                if active.unsigned_origin.is_some() {
                    return fail("PROFILE_REQUIRED");
                }
            }
        }
        Ok(())
    }

    pub(super) fn protected_client(client: &Client<'_>) -> Result<Option<Self>> {
        if !approval::active(client.project)? {
            return Ok(None);
        }
        let project = selection::project_directory(client.project)?;
        let profile = Self::read_profile(project, approval::path(client.project)?)?;
        let bound = profile.client(None)?;
        if bound.id != client.id
            || bound.state != client.state
            || bound.target != client.target
            || bound.rules != client.rules
            || bound.nested_ignore != client.nested_ignore
            || bound.roots != client.roots
        {
            return fail("PROTECTED_BINDING_REQUIRED");
        }
        Ok(Some(profile))
    }

    fn read_profile(project: PathBuf, file: PathBuf) -> Result<Self> {
        let protected = approval::active(&project)?;
        let file = if protected {
            approval::path(&project)?
        } else {
            file
        };
        if !file.try_exists()? {
            return fail("NOT_CONFIGURED");
        }
        selection::project_directory(file.parent().ok_or(Error::UnsafePath)?)?;
        let bytes = read(&file)?;
        let mut profile: Self =
            serde_json::from_slice(&bytes).map_err(|_| Error::Sync("INVALID_CONFIG"))?;
        if profile.require_uac != protected {
            return fail("UNTRUSTED_POLICY");
        }
        if protected {
            profile.policy_hash = Some(digest(&bytes));
        }
        if !matches!(
            (profile.schema, profile.nested_ignore),
            (1, None) | (2, Some(_))
        ) || !profile.project.is_absolute()
            || !profile.state.is_absolute()
            || !matches!(profile.format.as_str(), "short" | "json")
            || profile.rules.as_ref().is_some_and(|p| !p.is_absolute())
            || profile
                .remote
                .as_ref()
                .is_some_and(|r| !r.target.is_absolute())
            || profile.project.canonicalize()? != project.canonicalize()?
        {
            return fail("INVALID_CONFIG");
        }
        validate_id(&profile.id)?;
        if profile.connector.is_some() && (protected || profile.remote.is_none()) {
            return fail("INVALID_CONNECTOR_BINDING");
        }
        if let Some(policy) = &profile.signing {
            policy.validate()?;
        }
        if profile.encryption_pending
            && (profile.encryption.is_some()
                || profile.remote.is_some()
                || profile.signing.is_some()
                || protected)
        {
            return fail("ENCRYPTION_SETUP_INCOMPLETE");
        }
        if let Some(encryption) = &mut profile.encryption {
            if protected {
                return fail("ENCRYPTED_PROTECTED_SETUP_UNSUPPORTED");
            }
            encryption.bind(file.with_file_name("encryption"))?;
        } else if profile.remote.is_some() && file.with_file_name("encryption").try_exists()? {
            return fail("ENCRYPTION_SETUP_INCOMPLETE");
        }
        profile.file = file;
        profile.author = profile.read_author()?;
        Ok(profile)
    }

    pub fn location(&self) -> &Path {
        &self.file
    }

    // Serialize configuration edits with switch and reject a profile loaded
    // before another process committed a new binding.
    fn lock_settings(&self) -> Result<fs::File> {
        let lock = self.lock_transition()?;
        // Activation atomically saves a signing policy or unsigned checkpoint.
        // After that point a surviving spool is cleanup evidence only.
        if self.signing.is_none()
            && self.unsigned_origin.is_none()
            && marker(
                self.file.parent().ok_or(Error::UnsafePath)?,
                "successor.pending",
            )?
        {
            return fail("PROTECTION_TRANSITION_PENDING");
        }
        Ok(lock)
    }

    fn lock_transition(&self) -> Result<fs::File> {
        let state = selection::project_directory(&self.state)?;
        let lock = super::lock_client(&state)?;
        check_cutover(&state)?;
        if Self::read_profile(self.project.clone(), self.file.clone())? != *self {
            return fail("PROFILE_CHANGED");
        }
        Ok(lock)
    }

    fn persist(&self, replace: bool) -> Result<()> {
        if self.require_uac {
            return approval::protect(self, "update protected profile");
        }
        if approval::active(&self.project)? {
            return fail("POLICY_CHANGED");
        }
        let data = serde_json::to_vec_pretty(self).map_err(|_| Error::Sync("INVALID_CONFIG"))?;
        if !save(&self.file, &data, replace)? {
            return fail("ALREADY_CONFIGURED");
        }
        Ok(())
    }

    fn check_selection(&self) -> Result<()> {
        self.selected_status()?;
        let journal = self.state.join("journal.json");
        if journal.try_exists()? {
            selection::project_directory(&self.state)?;
            let previous: Journal =
                serde_json::from_slice(&read(&journal)?).map_err(|_| super::INVALID)?;
            if self.id != previous.project
                || self.client_for(&self.state).scope()? != previous.scope
            {
                return fail("SCOPE_CHANGED");
            }
        }
        Ok(())
    }

    fn client_for<'a>(&'a self, target: &'a Path) -> Client<'a> {
        Client {
            encryption: self.encryption.as_ref(),
            signing: self.signing.as_ref(),
            id: &self.id,
            project: &self.project,
            state: &self.state,
            target,
            roots: self.roots.iter().map(String::as_str).collect(),
            rules: self.rules.as_deref(),
            nested_ignore: self.includes_nested(),
        }
    }

    pub fn client(&self, name: Option<&str>) -> Result<Client<'_>> {
        self.require_connector()?;
        let remote = self.remote.as_ref().ok_or(Error::Sync("NO_REMOTE"))?;
        if name.is_some_and(|name| name != remote.name) {
            return fail("UNKNOWN_REMOTE");
        }
        let client = self.client_for(&remote.target);
        if let Some(origin) = &self.unsigned_origin {
            // Until the journal covers the full imported prefix, also check
            // read-only requests such as history, signing status and inspect.
            if !client
                .local_journal()?
                .is_some_and(|j| j.verified() >= origin.0)
            {
                let (_, history) = client.checked_timeline()?;
                super::check_origin(origin, &history)?;
            }
        }
        Ok(client)
    }

    pub fn local_diff(&self) -> Result<super::Changes> {
        let remote = self.remote.as_ref().ok_or(Error::Sync("NO_REMOTE"))?;
        self.client_for(&remote.target).diff()
    }

    pub fn edit_roots(&mut self, dirs: &[&str], add: bool) -> Result<()> {
        let _lock = self.lock_settings()?;
        for dir in dirs {
            let path = selection::project_directory(Path::new(dir))?;
            let relative = path
                .strip_prefix(&self.project)
                .map_err(|_| Error::UnsafePath)?;
            let name = relative
                .to_str()
                .ok_or(Error::UnsafePath)?
                .replace(std::path::MAIN_SEPARATOR, "/");
            if name.is_empty() {
                return Err(Error::UnsafePath);
            }
            if add {
                self.roots.push(name);
            } else if self.roots.contains(&name) {
                self.roots.retain(|r| r != &name);
            } else {
                return fail("UNKNOWN_ROOT");
            }
        }
        self.roots.sort();
        self.roots.dedup();
        self.check_selection()?;
        self.persist(true)
    }

    fn check_encryption_setup(&self) -> Result<()> {
        if let Some(policy) = &self.encryption {
            policy.check_identity()?;
        } else if self.encryption_pending || self.file.with_file_name("encryption").try_exists()? {
            return fail("ENCRYPTION_SETUP_INCOMPLETE");
        }
        Ok(())
    }

    fn prepare_remote(&mut self, name: &str, path: &Path) -> Result<()> {
        self.require_connector()?;
        self.check_encryption_setup()?;
        if self.remote.is_some() {
            return fail("REMOTE_EXISTS");
        }
        if name.is_empty()
            || name.starts_with('-')
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            return fail("INVALID_REMOTE");
        }
        let target = target_path(path, &self.id)?;
        separate(&self.project, &target)?;
        separate(&self.state, &target)?;
        separate(self.file.parent().ok_or(Error::UnsafePath)?, &target)?;
        self.remote = Some(Remote {
            name: name.into(),
            target,
        });
        Ok(())
    }

    fn set_remote(&mut self, name: &str, path: &Path, create: bool) -> Result<()> {
        self.prepare_remote(name, path)?;
        let store = Store {
            encryption: self.encryption.as_ref(),
            signing: self.signing.as_ref(),
            path: self.client(None)?.target,
            id: &self.id,
        };
        if create {
            store.init()?;
        }
        store.check()?;
        if (self.signing.is_some() || self.encryption.is_some()) && !create {
            self.client(None)?.checked_timeline()?;
        }
        Ok(())
    }

    pub fn add_remote(&mut self, name: &str, path: &Path, create: bool) -> Result<()> {
        let _lock = self.lock_settings()?;
        if create {
            self.require_no_signer()?;
        }
        if create && self.require_uac {
            // Validate and approve the binding before touching shared storage.
            let target = target_path(path, &self.id)?;
            selection::directory(&target)?;
            if fs::read_dir(&target)?.next().is_some() {
                return fail("TARGET_NOT_EMPTY");
            }
            self.prepare_remote(name, path)?;
            self.persist(true)?;
            return super::init(&target, &self.id);
        }
        self.set_remote(name, path, create)?;
        self.persist(true)
    }

    pub fn remove_remote(&mut self, name: &str) -> Result<()> {
        self.require_unsigned()?;
        let _lock = self.lock_settings()?;
        self.client(Some(name))?;
        self.remote = None;
        self.persist(true)
    }

    pub fn test_remote(&self, name: &str) -> Result<()> {
        let client = self.client(Some(name))?;
        if self.signing.is_some() || self.encryption.is_some() {
            client.checked_timeline()?;
        }
        Store {
            encryption: self.encryption.as_ref(),
            signing: self.signing.as_ref(),
            path: client.target,
            id: client.id,
        }
        .check()
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        let _lock = self.lock_settings()?;
        match key {
            "require_UAC" => {
                let enabled = value
                    .parse::<bool>()
                    .map_err(|_| Error::Sync("INVALID_SETTING"))?;
                if enabled {
                    self.require_connector()?;
                    self.check_encryption_setup()?;
                }
                if enabled && self.encryption.is_some() {
                    return fail("ENCRYPTED_PROTECTED_SETUP_UNSUPPORTED");
                }
                if enabled == self.require_uac {
                    return Ok(());
                }
                if enabled {
                    self.require_uac = true;
                    return approval::protect(self, "enable require_UAC");
                }
                let local = binding(&home()?, &self.project)?;
                separate(&self.project, local.parent().ok_or(Error::UnsafePath)?)?;
                if let Some(remote) = &self.remote {
                    separate(&remote.target, local.parent().ok_or(Error::UnsafePath)?)?;
                }
                approval::disable(self)?;
                self.file = local;
                self.require_uac = false;
                self.policy_hash = None;
                make_dir(self.file.parent().ok_or(Error::UnsafePath)?)?;
            }
            "format" if matches!(value, "short" | "json") => self.format = value.into(),
            "rules" => {
                self.rules = Some(std::path::absolute(value)?);
                self.check_selection()?;
            }
            _ => return fail("INVALID_SETTING"),
        }
        self.persist(true)
    }
}
