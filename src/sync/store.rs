//! The numbered manifest is the commit point. A writer can only claim a
//! previously unused slot, even if it lost its connection or read a stale tip.
use super::{
    Error, INVALID, MODE, Result, digest, fail,
    repository::{Repository, valid_oid},
};
use crate::selection::{directory, open_single_file};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

pub(super) const MARKER: &str = "mergesync.json";

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Marker {
    schema: u32,
    mode: String,
    project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lineage: Option<String>,
}

impl Marker {
    fn new(id: &str) -> Self {
        Self {
            schema: 1,
            mode: MODE.into(),
            project: id.into(),
            lineage: None,
        }
    }
}

pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open_single_file(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn encode<T: Serialize>(obj: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(obj).map_err(|_| INVALID)
}

pub(super) fn save(path: &Path, bytes: &[u8], replace: bool) -> Result<bool> {
    save_inner(path, bytes, replace, None)
}

fn save_inner(
    path: &Path,
    bytes: &[u8],
    replace: bool,
    owner: Option<(&Path, &str)>,
) -> Result<bool> {
    // Only normal archive publications have an owner. Local state writes,
    // target initialization, restart and replacement never cross the bridge.
    #[cfg(target_os = "linux")]
    if let Some((_, id)) = owner
        && !replace
        && let Some(created) = super::wsl::publish(path, id, bytes)?
    {
        if created && read(path)? != bytes {
            return fail("READBACK_FAILED");
        }
        return Ok(created);
    }
    let mut builder = tempfile::Builder::new();
    if owner.is_some() {
        builder.rand_bytes(super::upload::TOKEN_LEN);
    }
    let mut file = builder
        .prefix(".upload-")
        .suffix(".tmp")
        .tempfile_in(path.parent().ok_or(INVALID)?)?;
    let locked = owner.filter(|_| file.as_file().try_lock().is_ok());
    let receipt =
        locked.and_then(|(state, id)| super::upload::record(state, id, &file, bytes).ok());
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    if locked.is_some() {
        // A published file must immediately be readable by other clients.
        file.as_file().unlock()?;
    }
    let result = if replace {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    };
    if result.is_ok()
        && let Some(local) = receipt
    {
        let _ = fs::remove_file(local);
    }
    match result {
        Err(err) if !replace && err.error.kind() == io::ErrorKind::AlreadyExists => {
            return Ok(false);
        }
        // A racing SMB rename can report ACCESS_DENIED instead of FILE_EXISTS.
        // Recognize a lost claim only if the destination can actually be opened.
        // The caller must verify the winning bundle or reload the manifest chain.
        Err(err)
            if !replace
                && err.error.kind() == io::ErrorKind::PermissionDenied
                && open_single_file(path).is_ok() =>
        {
            return Ok(false);
        }
        Err(err) => return Err(err.error.into()),
        Ok(_) => {}
    }
    if read(path)? != bytes {
        return fail("READBACK_FAILED");
    }
    Ok(true)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Revision {
    // Keep the original signed or unsigned statement intact when a new
    // archive republishes the same commit under a new protection policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<Box<Revision>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<super::config::Proof>,
    pub schema: u32,
    pub project: String,
    pub scope: String,
    pub mode: String,
    pub revision: usize,
    pub previous: Option<String>,
    pub commit: String,
    pub source: String,
    pub bundle_sha256: String,
    pub events: Vec<super::push::Event>,
    // Omit both fields for schema 1 so existing journal receipts stay byte-identical.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub(super) struct Store<'a> {
    pub encryption: Option<&'a super::config::Encryption>,
    pub signing: Option<&'a super::config::Policy>,
    pub path: &'a Path,
    pub id: &'a str,
}

// A restart claims the next numbered slot just like a regular writer.
// The physical slot never rewinds. Logical revision numbers start at 1 again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Generation {
    pub slot: usize,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lineage: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reset {
    reset_schema: u32,
    project: String,
    scope: String,
    slot: usize,
    previous_receipt: String,
    nonce: String,
}

impl Generation {
    pub fn token(&self, history: &[Revision]) -> Result<String> {
        Ok(digest(&encode(&(self, history))?)[..24].to_owned())
    }

    pub fn require(&self, expected: &Self, history: &[Revision]) -> Result<()> {
        if self == expected {
            return Ok(());
        }
        if self.lineage != expected.lineage || self.slot <= expected.slot {
            return fail("DIVERGED_HISTORY");
        }
        Err(Error::Reinitialized {
            token: self.token(history)?,
            revision: history.len(),
        })
    }

    fn bundle_name(&self, hash: &str) -> String {
        if self.slot == 0 {
            format!("{hash}.bundle")
        } else {
            format!("g{}-{hash}.bundle", self.slot)
        }
    }
}

pub(super) struct Archive {
    pub objects: std::collections::BTreeMap<String, String>,
    pub generations: Vec<(Generation, Vec<Revision>)>,
}

impl Store<'_> {
    fn seal(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        match self.encryption {
            Some(p) => p.seal(&bytes),
            None => Ok(bytes),
        }
    }

    fn open(&self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        match self.encryption {
            Some(p) => p.open(&bytes),
            None => Ok(bytes),
        }
    }

    fn encrypted_marker(&self) -> Result<Marker> {
        let group = self.encryption.ok_or(INVALID)?.fingerprint()?;
        let signer = self.signing.map(|p| &p.archive);
        Ok(Marker {
            schema: 4,
            project: self.id.to_owned(),
            mode: super::protection_mode(signer.is_some(), true).into(),
            lineage: Some(digest(&encode(&(group, signer))?)),
        })
    }

    pub fn init(&self) -> Result<()> {
        self.initialize(None)
    }

    pub fn initialize(&self, lineage: Option<String>) -> Result<()> {
        directory(self.path)?;
        if fs::read_dir(self.path)?.next().is_some() {
            return fail("TARGET_NOT_EMPTY");
        }
        let mut marker = Marker::new(self.id);
        if let Some(policy) = self.signing {
            if lineage.is_some() || policy.legacy != 0 {
                return Err(INVALID);
            }
            marker.schema = 3;
            marker.mode = "SIGNED_PLAINTEXT".into();
            marker.lineage = Some(policy.archive.clone());
        }
        if lineage.is_some() {
            marker.schema = 2;
            marker.lineage = lineage;
        }
        if self.encryption.is_some() {
            if marker.schema == 2 {
                return fail("ENCRYPTED_OPERATION_UNSUPPORTED");
            }
            marker = self.encrypted_marker()?;
        }
        let bytes = self.seal(encode(&marker)?)?;
        if !save(&self.path.join(MARKER), &bytes, false)? {
            return fail("TARGET_EXISTS");
        }
        if self.encryption.is_some() {
            self.check()?;
        }
        Ok(())
    }

    pub fn check(&self) -> Result<()> {
        self.lineage().map(|_| ())
    }

    // A profile-only conversion still lets an independent older client write
    // up to the first signed revision. Change the marker before reporting success.
    // The operator must quiesce all writers, including disconnected peers.
    pub fn seal_legacy(&self) -> Result<()> {
        let policy = self.signing.ok_or(INVALID)?;
        if policy.legacy == 0 {
            return Err(INVALID);
        }
        directory(self.path)?;
        let path = self.path.join(MARKER);
        // The first verified manifest is immutable across this transition.
        // Windows cannot replace a marker held open by the converting process.
        let guard = open_single_file(&self.path.join("0000000000000001.json"))?;
        guard.try_lock().map_err(|_| Error::Sync("CLIENT_BUSY"))?;
        let mut marker: Marker = serde_json::from_slice(&read(&path)?).map_err(|_| INVALID)?;
        if marker != Marker::new(self.id) {
            return fail("SIGNING_TARGET_MISMATCH");
        }
        marker.schema = 3;
        marker.mode = "SIGNED_PLAINTEXT".into();
        marker.lineage = Some(policy.archive.clone());
        save(&path, &encode(&marker)?, true)?;
        guard.unlock()?;
        self.check()
    }

    // The pinned WSL bridge only moves bytes. The Linux client owns trust.
    #[cfg(windows)]
    pub fn transport_is_signed(&self) -> Result<bool> {
        let m: Marker =
            serde_json::from_slice(&read(&self.path.join(MARKER))?).map_err(|_| INVALID)?;
        if m.schema == 3
            && m.project == self.id
            && m.mode == "SIGNED_PLAINTEXT"
            && m.lineage
                .as_ref()
                .is_some_and(|id| crate::exchange::snapshot::decode::<32>(id).is_ok())
        {
            return Ok(true);
        }
        self.check()?;
        Ok(false)
    }

    fn lineage(&self) -> Result<Option<String>> {
        directory(self.path)?;
        let marker: Marker = serde_json::from_slice(&self.open(read(&self.path.join(MARKER))?)?)
            .map_err(|_| INVALID)?;
        if self.encryption.is_some() {
            if marker != self.encrypted_marker()? {
                return fail("ENCRYPTION_TARGET_MISMATCH");
            }
            return Ok(None);
        }
        if let Some(policy) = self.signing {
            if marker.schema == 3
                && marker.project == self.id
                && marker.mode == "SIGNED_PLAINTEXT"
                && marker.lineage.as_ref() == Some(&policy.archive)
            {
                return Ok(None);
            }
            return fail("SIGNING_TARGET_MISMATCH");
        }
        if marker.schema == 3 {
            return fail("SIGNING_TRUST_REQUIRED");
        }
        if marker == Marker::new(self.id) {
            return Ok(None);
        }
        if marker.schema != 2
            || marker.project != self.id
            || marker.mode != MODE
            || !marker
                .lineage
                .as_ref()
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return fail("WRONG_TARGET");
        }
        Ok(marker.lineage)
    }

    fn bundle(&self, generation: &Generation, item: &Revision) -> Result<Vec<u8>> {
        let bytes = read(&self.path.join(generation.bundle_name(&item.bundle_sha256)))?;
        if digest(&bytes) != item.bundle_sha256 {
            return Err(INVALID);
        }
        self.open(bytes)
    }

    fn manifests(&self) -> Result<Vec<std::path::PathBuf>> {
        let mut paths = Vec::new();
        for entry in fs::read_dir(self.path)? {
            let item = entry?;
            let name = item.file_name();
            let name = name.to_str().ok_or(INVALID)?;
            if matches!(
                name,
                MARKER | "client.lock" | "credentials.txt" | "journal.json"
            ) || name.ends_with(".bundle")
                || (name.starts_with(".upload-") && name.ends_with(".tmp"))
            {
                continue;
            }
            if !name.ends_with(".json") {
                return Err(INVALID);
            }
            paths.push(item.path());
        }
        paths.sort();
        Ok(paths)
    }

    pub fn timeline(&self, scope: &str) -> Result<(Generation, Vec<Revision>)> {
        let mut generation = Generation {
            lineage: self.lineage()?,
            ..Generation::default()
        };
        let paths = self.manifests()?;
        let mut current = Vec::new();
        for path in paths.iter().rev() {
            let bytes = self.open(read(path)?)?;
            if let Ok(reset) = serde_json::from_slice::<Reset>(&bytes) {
                if self.encryption.is_some() {
                    return fail("ENCRYPTED_OPERATION_UNSUPPORTED");
                }
                if self.signing.is_some() {
                    return fail("SIGNED_RESET_REJECTED");
                }
                if reset.reset_schema != 1
                    || reset.project != self.id
                    || reset.slot == 0
                    || *path != self.path.join(format!("{:016}.json", reset.slot))
                {
                    return Err(INVALID);
                }
                if reset.scope != scope {
                    return fail("SCOPE_CHANGED");
                }
                generation = Generation {
                    slot: reset.slot,
                    id: digest(&bytes),
                    lineage: generation.lineage,
                };
                break;
            }
            let item = serde_json::from_slice::<Revision>(&bytes).map_err(|_| INVALID)?;
            if (item.schema == 3 || self.encryption.is_some()) && encode(&item)? != bytes {
                return Err(INVALID);
            }
            current.push((path, item));
        }
        let history = self.validate_chain(scope, &generation, current.into_iter().rev())?;
        if let Some(policy) = self.signing {
            policy.verify(&history)?;
            policy.check_history_access(self, &generation, &history)?;
        }
        Ok((generation, history))
    }

    fn validate_chain<'a>(
        &self,
        scope: &str,
        generation: &Generation,
        items: impl Iterator<Item = (&'a std::path::PathBuf, Revision)>,
    ) -> Result<Vec<Revision>> {
        let mut history: Vec<Revision> = Vec::new();
        for (index, (path, item)) in items.enumerate() {
            let slot = generation.slot.checked_add(index + 1).ok_or(INVALID)?;
            let signed = self.signing.is_some_and(|p| index >= p.legacy);
            if signed != (item.schema == 3)
                || signed != item.proof.is_some()
                || !matches!(
                    (item.schema, item.captured_at, item.published_at),
                    (1, None, None) | (2 | 3, Some(_), Some(_))
                )
                || item.project != self.id
                || item.mode != super::protection_mode(signed, self.encryption.is_some())
                || item.revision != index + 1
                || *path != self.path.join(format!("{slot:016}.json"))
                || !valid_oid(&item.commit)
                || !valid_oid(&item.source)
                || item.previous.as_ref() != history.last().map(|r| &r.commit)
                || item.bundle_sha256.len() != 64
                || !item.bundle_sha256.bytes().all(|c| c.is_ascii_hexdigit())
            {
                return Err(INVALID);
            }
            if item.scope != scope {
                return fail("SCOPE_CHANGED");
            }
            super::config::Policy::verify_originals(&item, history.last())?;
            history.push(item);
        }
        Ok(history)
    }

    /// Inventory only committed objects. A destructive restart may have
    /// retired a whole generation. A partial retained chain is never enough.
    pub fn inventory(&self, scope: &str) -> Result<Archive> {
        let lineage = self.lineage()?;
        let paths = self.manifests()?;
        let mut objects = std::collections::BTreeMap::new();
        objects.insert(MARKER.to_owned(), digest(&read(&self.path.join(MARKER))?));
        let mut generations = Vec::new();
        let mut generation = Generation {
            lineage: lineage.clone(),
            ..Generation::default()
        };
        let mut current = Vec::new();
        let mut finish = |generation: &Generation,
                          items: Vec<(&std::path::PathBuf, Revision)>|
         -> Result<Vec<Revision>> {
            let history = self.validate_chain(scope, generation, items.into_iter())?;
            for item in &history {
                self.bundle(generation, item)?;
                objects.insert(
                    generation.bundle_name(&item.bundle_sha256),
                    item.bundle_sha256.clone(),
                );
            }
            Ok(history)
        };
        let mut manifests = Vec::new();
        for path in &paths {
            let bytes = read(path)?;
            let hash = digest(&bytes);
            manifests.push((
                path.file_name()
                    .and_then(|n| n.to_str())
                    .ok_or(INVALID)?
                    .to_string(),
                hash.clone(),
            ));
            if let Ok(reset) = serde_json::from_slice::<Reset>(&bytes) {
                let history = finish(&generation, std::mem::take(&mut current))?;
                if reset.reset_schema != 1
                    || reset.project != self.id
                    || reset.scope != scope
                    || reset.slot <= generation.slot
                    || reset.nonce.is_empty()
                    || reset.previous_receipt.len() != 64
                    || !reset
                        .previous_receipt
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit())
                    || *path != self.path.join(format!("{:016}.json", reset.slot))
                    || ((!history.is_empty() || reset.slot == generation.slot + 1)
                        && (reset.slot != generation.slot + history.len() + 1
                            || reset.previous_receipt != super::receipt(&history)?))
                {
                    return Err(INVALID);
                }
                generations.push((generation, history));
                generation = Generation {
                    slot: reset.slot,
                    id: hash,
                    lineage: lineage.clone(),
                };
            } else {
                current.push((
                    path,
                    serde_json::from_slice::<Revision>(&bytes).map_err(|_| INVALID)?,
                ));
            }
        }
        let history = finish(&generation, current)?;
        generations.push((generation, history));
        objects.extend(manifests);
        Ok(Archive {
            objects,
            generations,
        })
    }

    pub fn history(&self, scope: &str, expected: &Generation) -> Result<Vec<Revision>> {
        let (generation, history) = self.timeline(scope)?;
        generation.require(expected, &history)?;
        Ok(history)
    }

    pub fn restart(
        &self,
        scope: &str,
        old: &Generation,
        history: &[Revision],
    ) -> Result<Generation> {
        self.verify(old, history)?;
        let slot = old.slot.checked_add(history.len() + 1).ok_or(INVALID)?;
        let bytes = encode(&Reset {
            reset_schema: 1,
            project: self.id.into(),
            scope: scope.into(),
            slot,
            previous_receipt: super::receipt(history)?,
            nonce: format!("{:?}", std::time::SystemTime::now()),
        })?;
        if !save(&self.path.join(format!("{slot:016}.json")), &bytes, false)? {
            return fail("TARGET_CHANGED");
        }
        // The reset is committed. Never remove by wildcard or follow paths
        // supplied by the share. Only retire verified members of this timeline.
        let cleanup = || -> Result<()> {
            let mut hashes = std::collections::BTreeSet::new();
            for item in history {
                let path = self
                    .path
                    .join(format!("{:016}.json", old.slot + item.revision));
                let found: Revision = serde_json::from_slice(&read(&path)?).map_err(|_| INVALID)?;
                if encode(&found)? != encode(item)? {
                    return Err(INVALID);
                }
                fs::remove_file(path)?;
                if hashes.insert(&item.bundle_sha256) {
                    self.bundle(old, item)?;
                    fs::remove_file(self.path.join(old.bundle_name(&item.bundle_sha256)))?;
                }
            }
            Ok(())
        };
        cleanup().map_err(|_| Error::Sync("RESET_COMMITTED_CLEANUP_INCOMPLETE"))?;
        Ok(Generation {
            slot,
            id: digest(&bytes),
            lineage: old.lineage.clone(),
        })
    }

    pub fn download(
        &self,
        generation: &Generation,
        repo: &Repository,
        history: &[Revision],
        start: usize,
    ) -> Result<()> {
        for (index, item) in history.iter().enumerate() {
            let bytes = self.bundle(generation, item)?;
            if index >= start {
                repo.import(&bytes, &item.commit, item.previous.as_deref(), &item.source)?;
            }
        }
        Ok(())
    }

    pub fn verify(&self, generation: &Generation, history: &[Revision]) -> Result<()> {
        for item in history {
            self.bundle(generation, item)?;
        }
        Ok(())
    }

    pub fn publish(
        &self,
        generation: &Generation,
        repo: &Repository,
        item: &mut Revision,
        history: &[Revision],
    ) -> Result<bool> {
        self.publish_with_signing_state(
            generation,
            repo,
            item,
            history,
            repo.path.parent().ok_or(INVALID)?,
        )
    }

    // A protection migration publishes from a private scratch repository.
    // Keep upload receipts beside that repository and keys in the client state.
    pub(super) fn publish_with_signing_state(
        &self,
        generation: &Generation,
        repo: &Repository,
        item: &mut Revision,
        history: &[Revision],
        signing_state: &Path,
    ) -> Result<bool> {
        if self.lineage()? != generation.lineage {
            return fail("DIVERGED_HISTORY");
        }
        item.captured_at = Some(repo.capture_time(&item.source)?);
        let bytes = self.seal(repo.bundle(&item.commit, item.previous.as_deref())?)?;
        let owner = Some((repo.path.parent().ok_or(INVALID)?, self.id));
        item.bundle_sha256 = digest(&bytes);
        item.published_at = Some(chrono::Utc::now());
        if let Some(policy) = self.signing {
            policy.check_publication(repo, self.id, item)?;
            let current = self.history(&item.scope, generation)?;
            if super::receipt(&current)? != super::receipt(history)? {
                return Ok(false);
            }
            policy.sign(signing_state, item, history)?;
        }
        let manifest = self.seal(encode(item)?)?;
        super::config::connector::check_publication(&bytes, &manifest)?;
        let path = self.path.join(generation.bundle_name(&item.bundle_sha256));
        if !save_inner(&path, &bytes, false, owner)? && read(&path)? != bytes {
            return Err(INVALID);
        }
        if self.lineage()? != generation.lineage {
            return fail("DIVERGED_HISTORY");
        }
        let slot = generation.slot.checked_add(item.revision).ok_or(INVALID)?;
        let name = format!("{slot:016}.json");
        super::config::connector::publish(
            self.path,
            self.id,
            &generation.bundle_name(&item.bundle_sha256),
            &bytes,
            &name,
            &manifest,
        )?;
        let path = self.path.join(name);
        if !save_inner(&path, &manifest, false, owner)? {
            return Ok(false);
        }
        if self.encryption.is_some() && read(&path)? != manifest {
            return fail("READBACK_FAILED");
        }
        self.bundle(generation, item)?;
        Ok(true)
    }
}
