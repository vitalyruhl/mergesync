//! A single atomic profile replacement is the commit point. The immutable
//! record retains the old binding and journal. A pending token fences writers
//! across a crash on either side of that replacement.
use super::*;
use crate::sync::{Generation, INVALID, encode, receipt};

#[derive(Serialize, Deserialize)]
struct Evidence {
    operation: String,
    project: String,
    scope: String,
    generation: Generation,
    applied: usize,
    source: PathBuf,
    source_revision: usize,
    source_digest: String,
    destination: PathBuf,
    revision: usize,
    digest: String,
    bundle_sha256: String,
}

#[derive(Serialize)]
pub struct SwitchReport {
    #[serde(flatten)]
    report: Evidence,
    expect: String,
    activated: bool,
    warning: &'static str,
}

const WARNING: &str =
    "Unsigned plaintext. Pause writers. The next sync can apply newer revisions and deletions.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    original: Profile,
    journal: Journal,
    source_id: (u64, u64),
    destination_id: (u64, u64),
    report: Evidence,
}

// Ask for directory creation rights without creating a test object.
#[cfg(windows)]
fn directory_id(path: &Path, write: bool) -> Result<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ADD_FILE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES,
    };
    let dir = fs::File::options()
        .access_mode(FILE_READ_ATTRIBUTES | if write { FILE_ADD_FILE } else { 0 })
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let info = winapi_util::file::information(&dir)?;
    Ok((info.volume_serial_number(), info.file_index()))
}

#[cfg(unix)]
fn directory_id(path: &Path, write: bool) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    if write {
        let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| Error::UnsafePath)?;
        // SAFETY: name is a live NUL-terminated path for the duration of access.
        if unsafe { libc::access(name.as_ptr(), libc::W_OK | libc::X_OK) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
    }
    let m = fs::metadata(path)?;
    Ok((m.dev(), m.ino()))
}

pub(super) fn archive_id(path: &Path, write: bool) -> Result<(u64, u64)> {
    // Unlike local project roots, storage can be a UNC share.
    for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if let Some(name) = dir.file_name() {
            selection::validate_name(name.to_str().ok_or(Error::UnsafePath)?)?;
        }
        selection::directory(dir)?;
    }
    let id = directory_id(path, write)?;
    if id.1 == 0 {
        return Err(Error::UnsafePath);
    }
    Ok(id)
}

impl Profile {
    pub(super) fn with_target(&self, name: &str, path: &Path) -> Result<Self> {
        let mut next = self.clone();
        next.remote = None;
        next.prepare_remote(name, path)?;
        Ok(next)
    }

    pub(super) fn archive_pair(
        &self,
        name: &str,
        destination: &Path,
    ) -> Result<((u64, u64), (u64, u64))> {
        let client = self.client(Some(name))?;
        self.with_target(name, destination)?;
        separate(client.target, destination)?;
        let source_id = archive_id(client.target, false)?;
        let destination_id = archive_id(destination, true)?;
        if source_id == destination_id {
            return Err(Error::UnsafePath);
        }
        let resolved = destination.canonicalize()?;
        for dir in [
            client.target,
            &self.project,
            &self.state,
            self.file.parent().ok_or(Error::UnsafePath)?,
        ] {
            separate(&dir.canonicalize()?, &resolved)?;
        }
        Ok((source_id, destination_id))
    }

    pub(super) fn clean_journal(&self) -> Result<Journal> {
        let client = self.client(None)?;
        let journal = client
            .local_journal()?
            .ok_or(Error::Sync("ESTABLISHED_CLIENT_REQUIRED"))?;
        if !journal.pending.is_empty()
            || journal.applying.is_some()
            || journal.conflict.is_some()
            || journal.recheck.is_some()
        {
            return fail("PENDING_WORK");
        }
        if journal.applied == 0 {
            return fail("ESTABLISHED_CLIENT_REQUIRED");
        }
        let changes = client.diff()?;
        if !changes.added.is_empty() || !changes.modified.is_empty() || !changes.deleted.is_empty()
        {
            return fail("LOCAL_CHANGES");
        }
        Ok(journal)
    }

    fn review_switch(&self, name: &str, destination: &Path) -> Result<Record> {
        let client = self.client(Some(name))?;
        let (source_id, destination_id) = self.archive_pair(name, destination)?;
        let journal = self.clean_journal()?;
        let inspect = |path: &Path| {
            let store = Store {
                path,
                id: &self.id,
                encryption: None,
                signing: None,
            };
            let (generation, history) = store.timeline(&journal.scope)?;
            if generation != journal.generation {
                return fail("DIVERGED_HISTORY");
            }
            journal.check(&history)?;
            store.verify(&generation, &history)?;
            Ok(history)
        };
        let source = inspect(client.target)?;
        let history = inspect(destination)?;
        let source_digest = receipt(&source)?;
        if source.len() > history.len() || receipt(&history[..source.len()])? != source_digest {
            return fail("DIVERGED_HISTORY");
        }
        let tip = history.last().ok_or(Error::Sync("DIVERGED_HISTORY"))?;
        let report = Evidence {
            operation: "remote switch".into(),
            project: self.id.clone(),
            scope: journal.scope.clone(),
            generation: journal.generation.clone(),
            applied: journal.applied,
            source: client.target.to_owned(),
            source_revision: source.len(),
            source_digest,
            destination: destination.to_owned(),
            revision: history.len(),
            digest: receipt(&history)?,
            bundle_sha256: tip.bundle_sha256.clone(),
        };
        Ok(Record {
            original: self.clone(),
            journal,
            source_id,
            destination_id,
            report,
        })
    }

    fn activate_switch(&self, name: &str, destination: &Path, token: &str) -> Result<()> {
        let next = self.with_target(name, destination)?;
        if Self::load()? != *self
            || digest(&encode(&self.review_switch(name, destination)?)?) != token
        {
            return fail("TARGET_CHANGED");
        }
        if self.require_uac {
            approval::protect(&next, "remote switch")
        } else {
            next.persist(true)
        }
    }

    /// Preview a switch without writing, or confirm exactly the reviewed record.
    pub fn switch_remote(
        &self,
        name: &str,
        path: &Path,
        expect: Option<&str>,
    ) -> Result<SwitchReport> {
        self.require_unsigned()?;
        let current = self.client(Some(name))?;
        let destination = target_path(path, &self.id)?;
        let state = selection::project_directory(&self.state)?;
        let pending = state.join("switch.pending");
        let _lock = self.cutover_lock()?;
        if !marker(&state, "switch.pending")? {
            check_cutover(&state)?;
        }
        let Some(token) = expect else {
            check_cutover(&state)?;
            let record = self.review_switch(name, &destination)?;
            return Ok(SwitchReport {
                expect: digest(&encode(&record)?),
                report: record.report,
                activated: false,
                warning: WARNING,
            });
        };
        if token.len() != 64 || !token.bytes().all(|c| c.is_ascii_hexdigit()) {
            return fail("TARGET_CHANGED");
        }
        let retry = marker(&state, "switch.pending")?;
        if retry && read(&pending)? != token.as_bytes() {
            return fail("SWITCH_PENDING");
        }
        let backup = state.join(format!("switch-{token}.json"));
        if retry && (!backup.try_exists()? || digest(&read(&backup)?) != token) {
            return fail("SWITCH_PENDING");
        }
        let record = if current.target == destination {
            // Already committed. Never activate a path supplied by a recovery file.
            let bytes = read(&backup)?;
            if digest(&bytes) != token {
                return fail("TARGET_CHANGED");
            }
            let saved: Record = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            let original = self.with_target(name, &saved.report.source)?;
            if saved.report.destination != destination
                || encode(&original)? != encode(&saved.original)?
                || digest(&encode(&original.review_switch(name, &destination)?)?) != token
            {
                return fail("TARGET_CHANGED");
            }
            approval::authorize(self, "remote switch retry")?;
            saved
        } else {
            let record = self.review_switch(name, &destination)?;
            let bytes = encode(&record)?;
            if digest(&bytes) != token {
                return fail("TARGET_CHANGED");
            }
            if !retry && !save(&backup, &bytes, false)? && read(&backup)? != bytes {
                return fail("READBACK_FAILED");
            }
            if !retry && !save(&pending, token.as_bytes(), false)? {
                return fail("SWITCH_PENDING");
            }
            if let Err(e) = self.activate_switch(name, &destination, token) {
                if Self::load()? == *self && read(&pending)? == token.as_bytes() {
                    fs::remove_file(&pending)?;
                }
                return Err(e);
            }
            record
        };
        if marker(&state, "switch.pending")? {
            if read(&pending)? != token.as_bytes() {
                return fail("SWITCH_PENDING");
            }
            fs::remove_file(pending)?;
        }
        Ok(SwitchReport {
            report: record.report,
            expect: token.into(),
            activated: true,
            warning: WARNING,
        })
    }
}
