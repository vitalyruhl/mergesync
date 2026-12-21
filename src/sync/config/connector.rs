//! Host-local, explicitly invoked providers.
use super::*;
use crate::sync::{Files, Revision, repository::Repository};
use serde_json::{Value, json};
use std::{cell::RefCell, io::Read, rc::Rc};

mod mirror;
mod protocol;
pub(in crate::sync) use mirror::{publish, recheck, recheck_after_apply};
pub(super) use protocol::check_size;

const BAD: Error = Error::Sync("INVALID_CONNECTOR");
const TOOL: Error = Error::Sync("INVALID_CONNECTOR_PROVIDER");
const CLEANUP: Error = Error::Sync("CONNECTOR_CLEANUP_PENDING");

fn local_disk(path: &Path) -> Result<()> {
    if !path.is_absolute() {
        return Err(TOOL);
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return Err(TOOL);
        };
        let Prefix::Disk(letter) = prefix.kind() else {
            return Err(TOOL);
        };
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // SAFETY: root is a NUL-terminated drive root and lives through this call.
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 3 | 6) {
            return Err(TOOL);
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Provider {
    path: PathBuf,
    sha256: String,
}

impl Provider {
    // Never consult PATH, a checkout, the mirror or provider-supplied arguments.
    fn pin(profile: &Profile, path: &Path) -> Result<Self> {
        let parent = path.parent().ok_or(TOOL)?;
        let name = path.file_name().and_then(|n| n.to_str()).ok_or(TOOL)?;
        local_disk(path)?;
        if !name.to_ascii_lowercase().ends_with(".exe") && cfg!(windows)
            || matches!(
                name.rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
                "bat" | "cmd" | "ps1" | "sh" | "py"
            )
        {
            return Err(TOOL);
        }
        selection::validate_name(name)?;
        for root in [
            &profile.project,
            &profile.state,
            profile.location().parent().ok_or(TOOL)?,
            &profile.remote.as_ref().ok_or(BAD)?.target,
        ] {
            separate(root, path)?;
        }
        selection::project_directory(parent)?;
        for ancestor in parent.ancestors() {
            if marker(ancestor, ".git")? || marker(ancestor, ".syncignore")? {
                return Err(TOOL);
            }
        }
        let mut bytes = vec![];
        const LIMIT: u64 = 64 * 1024 * 1024;
        let file = selection::open_single_file(path).map_err(|_| TOOL)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if file.metadata()?.permissions().mode() & 0o111 == 0 {
                return Err(TOOL);
            }
        }
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT
            || cfg!(windows) && !bytes.starts_with(b"MZ")
            || cfg!(target_os = "linux") && !bytes.starts_with(b"\x7fELF")
            || bytes.starts_with(b"#!")
        {
            return Err(TOOL);
        }
        Ok(Self {
            path: path.into(),
            sha256: digest(&bytes),
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Connector {
    target: String,
    connection: Option<Provider>,
    transfer: Option<Provider>,
    timeout_ms: u64,
    backup: bool,
}

fn token(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

impl Connector {
    pub(super) fn has_transfer(&self) -> bool {
        self.transfer.is_some()
    }

    pub fn is_backup(&self) -> bool {
        self.backup
    }

    fn purpose(&self) -> &'static str {
        if self.backup { "backup" } else { "shared" }
    }

    fn validate(&self, profile: &Profile) -> Result<()> {
        if profile.require_uac
            || profile.remote.is_none()
            || !token(&self.target)
            || !(1..=120_000).contains(&self.timeout_ms)
            || (self.connection.is_none() && self.transfer.is_none())
        {
            return Err(BAD);
        }
        if self.transfer.is_some() && (profile.encryption.is_none() || profile.signing.is_none()) {
            return fail("CONNECTOR_REQUIRES_SIGNED_ENCRYPTION");
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Usage {
    binding: String,
    job: String,
    handle: Option<String>,
}

struct Session {
    profile: Profile,
    config: Connector,
    writing: bool,
    usage: Usage,
    needs_release: bool,
    snapshot: Option<pending::Snapshot>,
    first_capture: bool,
    staging: RefCell<Option<PathBuf>>,
    head: RefCell<Option<mirror::Head>>,
}

thread_local! {
    // Permission lives on this thread only, for the duration of one CLI call.
    static ACTIVE: RefCell<Option<Rc<Session>>> = const { RefCell::new(None) };
}

pub(in crate::sync) fn backup_active() -> bool {
    ACTIVE.with_borrow(|slot| slot.as_ref().is_some_and(|s| s.config.is_backup()))
}

// Only our own unacknowledged publications may follow a backup checkpoint.
// Enforce this for the staged history as well as status and transfer retries.
pub(in crate::sync) fn check_backup_history(
    client: &Client<'_>,
    journal: Option<&Journal>,
    history: &[Revision],
) -> Result<()> {
    if !backup_active() {
        return Ok(());
    }
    let verified = journal.map_or(0, Journal::verified);
    for (index, item) in history.iter().skip(verified).enumerate() {
        if journal
            .and_then(|j| j.pending.get(index))
            .is_none_or(|p| p.commit != item.commit || p.commit != item.source)
            || client.signing.is_some_and(|s| {
                item.proof
                    .as_ref()
                    .is_none_or(|proof| proof.signer != s.public_key)
            })
        {
            return fail("BACKUP_TARGET_ADVANCED");
        }
    }
    Ok(())
}

// The final merge or manifest can differ from a local capture. Check both
// actual ciphertexts before creating even a local mirror object.
pub(in crate::sync) fn check_publication(bundle: &[u8], manifest: &[u8]) -> Result<()> {
    if transfer_active() {
        check_size(bundle)?;
        check_size(manifest)?;
    }
    Ok(())
}

fn transfer_active() -> bool {
    ACTIVE.with_borrow(|slot| slot.as_ref().is_some_and(|s| s.config.transfer.is_some()))
}

pub(in crate::sync) fn check_reviewed_capture(
    client: &Client<'_>,
    repo: &Repository,
    live: &Files,
    commit: &str,
    tip: &str,
) -> Result<()> {
    if transfer_active() && repo.load(tip, client.id)? != *live {
        pending::check_merge(client, repo, live, commit, tip)?;
    }
    Ok(())
}

pub(in crate::sync) fn is_active() -> bool {
    ACTIVE.with_borrow(Option::is_some)
}

pub(in crate::sync) fn permits_staging(profile: &Profile, path: &Path) -> bool {
    ACTIVE.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|s| &s.profile == profile && s.staging.borrow().as_deref() == Some(path))
    })
}

struct Active;
impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.with(|active| active.take());
    }
}

impl Session {
    fn start(profile: &Profile, config: &Connector, action: &str) -> Result<Self> {
        let binding = digest(&crate::sync::encode(&(
            &profile.project,
            &profile.id,
            &profile.state,
            &profile.remote,
            config,
        ))?);
        let mut random = [0; 32];
        getrandom::fill(&mut random).map_err(|_| BAD)?;
        let mut session = Self {
            profile: profile.clone(),
            config: config.clone(),
            writing: matches!(action, "sync" | "push" | "resolve"),
            usage: Usage {
                binding,
                job: digest(&random),
                handle: None,
            },
            needs_release: false,
            snapshot: None,
            first_capture: false,
            staging: RefCell::new(None),
            head: RefCell::new(None),
        };
        let path = session.pending_path();
        if marker(
            profile.location().parent().ok_or(BAD)?,
            "connector-cleanup.json",
        )? {
            let mut input = vec![];
            selection::open_single_file(&path)?
                .take(4097)
                .read_to_end(&mut input)?;
            let pending: Usage = serde_json::from_slice(&input).map_err(|_| CLEANUP)?;
            if pending.binding != session.usage.binding
                || !token(&pending.job)
                || pending.handle.as_ref().is_some_and(|s| !token(s))
            {
                return Err(CLEANUP);
            }
            let fresh = std::mem::replace(&mut session.usage, pending);
            session.needs_release = true;
            session.finish()?;
            session.usage = fresh;
        }
        // Never hold a previous lease hostage to an unavailable source or key.
        // A fresh job still captures its inputs before any new negotiation.
        let (snapshot, first_capture) = profile.prepare_connector_snapshot(action)?;
        session.snapshot = Some(snapshot);
        session.first_capture = first_capture;
        session.negotiate()?;
        if config.connection.is_some() {
            // A crash between acquire and recording the handle still leaves
            // a unique job for an idempotent release by the same provider.
            if !save(&path, &crate::sync::encode(&session.usage)?, false)? {
                return Err(CLEANUP);
            }
            session.needs_release = true;
            session.usage.handle = Some(session.acquire()?);
            save(&path, &crate::sync::encode(&session.usage)?, true)?;
        }
        Ok(session)
    }

    fn check_source(&self) -> Result<()> {
        self.snapshot
            .as_ref()
            .ok_or(BAD)?
            .check_source(&self.profile)?;
        self.profile.check_connector_binding()
    }

    fn pending_path(&self) -> PathBuf {
        self.profile
            .location()
            .with_file_name("connector-cleanup.json")
    }

    fn finish(&mut self) -> Result<()> {
        if std::mem::take(&mut self.needs_release) {
            self.release().map_err(|_| CLEANUP)?;
            fs::remove_file(self.pending_path()).map_err(|_| CLEANUP)?;
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

impl Profile {
    fn connector_status(&self) -> Result<Value> {
        let configured = self.connector.as_ref();
        Ok(json!({
            "configured": configured.is_some(),
            "connection": if configured.is_some_and(|c| c.connection.is_some()) {"wait_for_ready"} else {"direct"},
            "transfer": configured.is_some_and(|c| c.transfer.is_some()),
            "purpose": configured.map(Connector::purpose),
            "target": configured.map(|c| &c.target),
            "timeout_ms": configured.map(|c| c.timeout_ms),
            "cleanup_pending": marker(self.file.parent().ok_or(BAD)?, "connector-cleanup.json")?,
        }))
    }

    fn connector_lock(&self) -> Result<fs::File> {
        let path = self.file.with_file_name("connector.lock");
        let lock = match fs::File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(lock) => lock,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                selection::open_single_file(&path)?
            }
            Err(e) => return Err(e.into()),
        };
        lock.try_lock().map_err(|_| Error::Sync("CONNECTOR_BUSY"))?;
        Ok(lock)
    }

    pub fn connector_command(&mut self, args: &[&str]) -> Result<Value> {
        if self.require_uac {
            return Err(BAD);
        }
        if args == ["status"] {
            return self.connector_status();
        }
        let _session = self.connector_lock()?;
        let _settings = self.lock_settings()?;
        let before = self.connector_status()?;
        if before["cleanup_pending"] == true {
            return Err(CLEANUP);
        }
        if let Some(j) = self.client_for(&self.state).local_journal()?
            && (!j.pending.is_empty()
                || j.applying.is_some()
                || j.conflict.is_some()
                || j.recheck.is_some())
        {
            return fail("PENDING_WORK");
        }
        let mut next = self.clone();
        let operation = match args {
            ["set", target, connection, transfer, timeout]
            | ["set", target, connection, transfer, timeout, "backup"] => {
                if self.connector.is_some() {
                    return fail("CONNECTOR_EXISTS");
                }
                let config = Connector {
                    target: (*target).into(),
                    connection: (*connection != "direct")
                        .then(|| Provider::pin(self, Path::new(connection)))
                        .transpose()?,
                    transfer: (*transfer != "none")
                        .then(|| Provider::pin(self, Path::new(transfer)))
                        .transpose()?,
                    timeout_ms: timeout.parse().map_err(|_| BAD)?,
                    backup: args.len() == 6,
                };
                config.validate(self)?;
                next.connector = Some(config);
                "connector.set"
            }
            ["remove"] | ["remove", "keep-local-mirror"] => {
                let config = self.connector.as_ref().ok_or(BAD)?;
                if config.transfer.is_some() != (args.len() == 2) {
                    return fail("CONNECTOR_REMOVAL_REQUIRES_REVIEW");
                }
                next.connector = None;
                "connector.remove"
            }
            _ => return Err(BAD),
        };
        next.persist(true)?;
        *self = next;
        let after = self.connector_status()?;
        self.record_change(operation, before, after.clone())?;
        Ok(after)
    }

    pub fn require_connector(&self) -> Result<()> {
        if self.connector.is_some()
            && !ACTIVE.with_borrow(|slot| slot.as_ref().is_some_and(|s| &s.profile == self))
        {
            return fail("CONNECTOR_REQUIRED");
        }
        Ok(())
    }

    pub fn with_connector<T>(&self, action: &str, run: impl FnOnce() -> Result<T>) -> Result<T> {
        if self.require_uac
            || !matches!(
                action,
                "status" | "sync" | "push" | "pull" | "restore" | "resolve" | "adopt"
            )
        {
            return Err(BAD);
        }
        let config = self
            .connector
            .as_ref()
            .ok_or(Error::Sync("CONNECTOR_REQUIRED"))?;
        config.validate(self)?;
        if config.is_backup() && !matches!(action, "status" | "sync" | "push") {
            return fail("CONNECTOR_BACKUP_ONLY");
        }
        // Adopting a generation must preserve the prior queue verbatim.
        if action == "adopt" {
            if self.encryption.is_some() {
                return fail("ENCRYPTED_OPERATION_UNSUPPORTED");
            }
            if self.signing.is_some() {
                return fail("SIGNED_OPERATION_UNSUPPORTED");
            }
        }
        if is_active() {
            return fail("CONNECTOR_BUSY");
        }
        let _session = self.connector_lock()?;
        self.check_connector_binding()?;
        let mut session = Rc::new(Session::start(self, config, action)?);
        let work = (|| {
            self.check_connector_binding()?;
            ACTIVE.with(|active| active.replace(Some(Rc::clone(&session))));
            let _active = Active;
            let snapshot = session.snapshot.as_ref().ok_or(BAD)?;
            let ready = if session.config.transfer.is_some() {
                session.refresh()
            } else if config.is_backup() && session.first_capture {
                self.client(None)?.checked_timeline().map(drop)
            } else {
                Ok(())
            };
            if matches!(ready, Err(Error::Sync("BACKUP_TARGET_ADVANCED"))) && session.first_capture
            {
                self.reject_first_capture(snapshot)?;
            }
            ready?;
            self.check_connector_snapshot(snapshot)?;
            run()
        })();
        let cleanup = Rc::get_mut(&mut session).ok_or(BAD)?.finish();
        work.and_then(|out| cleanup.map(|()| out))
    }

    fn check_connector_binding(&self) -> Result<()> {
        if Self::read_profile(self.project.clone(), self.file.clone())? != *self {
            return fail("PROFILE_CHANGED");
        }
        super::check_cutover(&self.state)
    }
}
