//! Offline writers are an operator prerequisite. Never alter the old archive.
//! Publish the marker last so a partial copy cannot be opened as an archive.
use super::*;
use crate::sync::{
    Files, INVALID, files, receipt,
    repository::Repository,
    store::{Archive, MARKER},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) fn token_of(value: &Value) -> Result<String> {
    Ok(digest(&crate::sync::encode(value)?))
}

pub(super) fn require_token(token: &str) -> Result<()> {
    if token.len() != 64 || !token.bytes().all(|c| c.is_ascii_hexdigit()) {
        return fail("TARGET_CHANGED");
    }
    Ok(())
}

pub(super) fn retain(path: &Path, bytes: &[u8]) -> Result<()> {
    if !save(path, bytes, false)? && read(path)? != bytes {
        return fail("TARGET_CHANGED");
    }
    Ok(())
}

pub(super) fn verify_destination(
    dir: &Path,
    objects: &BTreeMap<String, String>,
    complete: bool,
) -> Result<()> {
    let mut count = 0;
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).ok_or(INVALID)?;
        // A killed writer can leave an uncommitted upload behind. Never
        // consume or delete it. Initial admission still requires an empty dir.
        if name.starts_with(".upload-")
            && name.ends_with(".tmp")
            && fs::symlink_metadata(&path)?.is_file()
        {
            continue;
        }
        let hash = objects.get(name).ok_or(Error::Sync("TARGET_CHANGED"))?;
        if digest(&read(&path)?) != *hash {
            return fail("TARGET_CHANGED");
        }
        count += 1;
    }
    if complete && count != objects.len() {
        return fail("TARGET_CHANGED");
    }
    Ok(())
}

pub(super) fn copy_objects(
    from: &Path,
    to: &Path,
    objects: &BTreeMap<String, String>,
) -> Result<()> {
    verify_destination(to, objects, false)?;
    for name in objects
        .keys()
        .filter(|n| n.as_str() != MARKER)
        .map(String::as_str)
        .chain([MARKER])
    {
        let bytes = read(&from.join(name))?;
        if objects.get(name) != Some(&digest(&bytes)) {
            return fail("SOURCE_CHANGED");
        }
        retain(&to.join(name), &bytes)?;
    }
    verify_destination(to, objects, true)
}

impl Profile {
    pub(super) fn cutover_lock(&self) -> Result<fs::File> {
        let state = selection::project_directory(&self.state)?;
        if !marker(&state, "journal.json")? {
            return fail("ESTABLISHED_CLIENT_REQUIRED");
        }
        let lock = selection::open_single_file(&state.join("client.lock"))?;
        lock.try_lock().map_err(|_| Error::Sync("CLIENT_BUSY"))?;
        if Self::load()? != *self {
            return fail("PROFILE_CHANGED");
        }
        Ok(lock)
    }

    pub(super) fn verify_restore(
        &self,
        dir: &Path,
        archive: &Archive,
        expected: &Files,
    ) -> Result<()> {
        let store = Store {
            encryption: None,
            signing: None,
            path: dir,
            id: &self.id,
        };
        let client = self.client(None)?;
        let mut restored = None;
        for (generation, history) in &archive.generations {
            let empty = crate::sync::repository::Scratch(tempfile::tempdir_in(&self.state)?);
            let repo = Repository::new(empty.path());
            repo.init()?;
            store.download(generation, &repo, history, 0)?;
            restored = history
                .last()
                .map(|tip| repo.load(&tip.commit, &self.id))
                .transpose()?;
        }
        let restored = restored.ok_or(INVALID)?;
        if restored != *expected {
            return fail("RESTORE_MISMATCH");
        }
        files::validate(
            &self.state,
            &self.project,
            &client.roots,
            client.rules,
            client.nested_ignore,
            &restored,
        )
    }

    fn migration(&self, name: &str, dst: &Path) -> Result<(Value, Archive)> {
        let (source_id, destination_id) = self.archive_pair(name, dst)?;
        let journal = self.clean_journal()?;
        let source = self.client(Some(name))?.target;
        let archive = Store {
            encryption: None,
            signing: None,
            path: source,
            id: &self.id,
        }
        .inventory(&journal.scope)?;
        let (generation, history) = archive.generations.last().ok_or(INVALID)?;
        if *generation != journal.generation {
            return fail("DIVERGED_HISTORY");
        }
        journal.check(history)?;
        if history.len() != journal.applied {
            return fail("SYNC_BEFORE_MIGRATION");
        }
        let report = json!({"operation":"remote migrate","project":self.id,"source":source,
            "destination":dst,"scope":journal.scope,"generation":generation,"revision":history.len(),
            "digest":receipt(history)?,"generations":archive.generations.len(),"objects":archive.objects.len()});
        let record = json!({"original":self,"journal":journal,"source_id":source_id,"destination_id":destination_id,
            "objects":archive.objects,"report":report});
        Ok((record, archive))
    }

    pub fn migrate_remote(&self, name: &str, path: &Path, expect: Option<&str>) -> Result<Value> {
        self.require_unsigned()?;
        let _lock = self.cutover_lock()?;
        let dst = target_path(path, &self.id)?;
        let active = self.client(Some(name))?.target == dst;
        let pending = self.state.join("migrate.pending");
        let retry = marker(&self.state, "migrate.pending")?;
        if !retry {
            check_cutover(&self.state)?;
        }
        if let Some(token) = expect {
            require_token(token)?;
        }
        if retry && expect.map(str::as_bytes) != Some(read(&pending)?.as_slice()) {
            return fail("MIGRATION_PENDING");
        }
        let mut original = self.clone();
        if active || retry {
            let token = expect.ok_or(Error::UnsafePath)?;
            let bytes = read(&self.state.join(format!("migrate-{token}.json")))?;
            if digest(&bytes) != token {
                return fail("TARGET_CHANGED");
            }
            let saved: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            if active {
                original = self.with_target(
                    name,
                    Path::new(saved["report"]["source"].as_str().ok_or(INVALID)?),
                )?;
            }
        }
        let (record, archive) = original.migration(name, &dst)?;
        let token = token_of(&record)?;
        if expect.is_some_and(|t| t != token) {
            return fail("TARGET_CHANGED");
        }
        if !active && !retry && fs::read_dir(&dst)?.next().is_some() {
            return fail("TARGET_NOT_EMPTY");
        }
        let mut report = record["report"].clone();
        report["expect"] = json!(token);
        report["warning"] = json!(
            "Unsigned plaintext. Pause all writers. Keep the original read-only until peers switch."
        );
        report["activated"] = json!(false);
        if expect.is_none() {
            return Ok(report);
        }
        let next = original.with_target(name, &dst)?;
        approval::authorize(&next, "remote migrate")?;
        if !active {
            if !retry {
                retain(
                    &self.state.join(format!("migrate-{token}.json")),
                    &crate::sync::encode(&record)?,
                )?;
                retain(&pending, token.as_bytes())?;
            }
            copy_objects(original.client(None)?.target, &dst, &archive.objects)?;
        }
        let copied = Store {
            encryption: None,
            signing: None,
            path: &dst,
            id: &self.id,
        }
        .inventory(record["report"]["scope"].as_str().ok_or(INVALID)?)?;
        if copied.objects != archive.objects {
            return fail("TARGET_CHANGED");
        }
        let client = self.client(None)?;
        let live = files::snapshot(
            client.project,
            &client.roots,
            client.rules,
            client.nested_ignore,
        )?;
        self.verify_restore(&dst, &copied, &live)?;
        verify_destination(&dst, &archive.objects, true)?;
        if Self::load()? != *self || original.migration(name, &dst)?.0 != record {
            return fail("SOURCE_CHANGED");
        }
        if !active {
            next.persist(true)?;
        }
        if !active || retry {
            if read(&pending)? != token.as_bytes() {
                return fail("MIGRATION_PENDING");
            }
            fs::remove_file(pending)?;
        }
        report["activated"] = json!(true);
        Ok(report)
    }
}
