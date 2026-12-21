//! Recovery is scoped to one locked, trusted local client state. Never enumerate
//! the share for cleanup or derive deletion authority from a remote filename.
use super::{
    INVALID, Result, digest,
    store::{self, Store},
};
use crate::selection::open_single_file;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::SystemTime,
};

const BLOCK: usize = 64 * 1024;
pub(super) const TOKEN_LEN: usize = 24;

#[derive(Serialize, Deserialize, PartialEq)]
struct Identity {
    volume: u64,
    index: u64,
    created: SystemTime,
}

fn identity(file: &File) -> Result<Identity> {
    let meta = file.metadata()?;
    #[cfg(unix)]
    let (volume, index) = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    #[cfg(windows)]
    let (volume, index) = {
        let info = winapi_util::file::information(file)?;
        (info.volume_serial_number(), info.file_index())
    };
    if index == 0 {
        return Err(INVALID);
    }
    Ok(Identity {
        volume,
        index,
        created: meta.created()?,
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    project: String,
    target: PathBuf,
    name: String,
    identity: Identity,
    bytes: u64,
    blocks: Vec<String>,
}

// Persist evidence before the first byte leaves the client. A crash before
// this point can leave an empty file, which we intentionally cannot reclaim.
pub(super) fn record(
    state: &Path,
    id: &str,
    file: &tempfile::NamedTempFile,
    bytes: &[u8],
) -> Result<PathBuf> {
    let path = file.path();
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    let receipt = Receipt {
        project: id.into(),
        target: path.parent().ok_or(INVALID)?.into(),
        name: name.into(),
        identity: identity(file.as_file())?,
        bytes: bytes.len() as u64,
        blocks: bytes.chunks(BLOCK).map(digest).collect(),
    };
    let local = state.join(format!("{name}.json"));
    if !store::save(&local, &store::encode(&receipt)?, false)? {
        return Err(INVALID);
    }
    Ok(local)
}

pub(super) fn recover(state: &Path, store: &Store<'_>) {
    let Ok(entries) = fs::read_dir(state) else {
        return;
    };
    for entry in entries.flatten() {
        let filename = entry.file_name();
        let Some(name) = filename.to_str().and_then(|s| s.strip_suffix(".json")) else {
            continue;
        };
        let Some(token) = name
            .strip_prefix(".upload-")
            .and_then(|s| s.strip_suffix(".tmp"))
        else {
            continue;
        };
        if token.len() == TOKEN_LEN && token.bytes().all(|b| b.is_ascii_alphanumeric()) {
            // A missing connection, busy file or ambiguous identity leaves the
            // receipt for a later successful sync. Other entries are independent.
            let _ = recover_one(store, &entry.path(), name);
        }
    }
}

fn recover_one(store: &Store<'_>, local: &Path, name: &str) -> Result<()> {
    let proof: Receipt = serde_json::from_slice(&store::read(local)?).map_err(|_| INVALID)?;
    if proof.project != store.id || proof.target != store.path || proof.name != name {
        return Err(INVALID);
    }
    store.check()?;
    let path = store.path.join(name);
    let mut file = match open_single_file(&path) {
        Err(super::Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => {
            fs::remove_file(local)?;
            return Ok(());
        }
        other => other?,
    };
    file.try_lock_shared().map_err(|_| INVALID)?;
    let len = file.metadata()?.len();
    if len == 0
        || identity(&file)? != proof.identity
        || len > proof.bytes
        || (len != proof.bytes && !len.is_multiple_of(BLOCK as u64))
    {
        return Err(INVALID);
    }
    let mut buf = vec![0; BLOCK];
    let mut remaining = len;
    for hash in &proof.blocks {
        if remaining == 0 {
            break;
        }
        let block = &mut buf[..remaining.min(BLOCK as u64) as usize];
        file.read_exact(block)?;
        if digest(block) != *hash {
            return Err(INVALID);
        }
        remaining -= block.len() as u64;
    }
    // Reopen without following links and check the directory entry again.
    // Cooperating clients never reuse another writer's random temporary name.
    if remaining != 0
        || file.metadata()?.len() != len
        || identity(&open_single_file(&path)?)? != proof.identity
    {
        return Err(INVALID);
    }
    fs::remove_file(path)?;
    fs::remove_file(local)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn interrupted(state: &Path, store: &Store<'_>) -> (File, PathBuf, PathBuf) {
        let mut file = tempfile::Builder::new()
            .prefix(".upload-")
            .rand_bytes(TOKEN_LEN)
            .suffix(".tmp")
            .tempfile_in(store.path)
            .unwrap();
        file.as_file().try_lock().unwrap();
        let data = vec![7; BLOCK + 5];
        let local = record(state, store.id, &file, &data).unwrap();
        file.write_all(&data[..BLOCK]).unwrap();
        file.as_file().sync_all().unwrap();
        let (handle, path) = file.keep().unwrap();
        (handle, path, local)
    }

    #[test]
    fn only_the_owner_recovers_a_verified_prefix_after_writer_exit() {
        let state = tempfile::tempdir().unwrap();
        let peer = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let store = Store {
            encryption: None,
            signing: None,
            path: target.path(),
            id: "demo",
        };
        store.init().unwrap();
        let (writer, path, proof) = interrupted(state.path(), &store);
        let other = target.path().join(".upload-abcdefghijklmnopqrstuvwx.tmp");
        fs::write(&other, "unrelated").unwrap();
        recover(state.path(), &store);
        assert!(path.exists() && proof.exists());
        drop(writer);
        recover(peer.path(), &store);
        assert!(path.exists() && proof.exists());
        recover(state.path(), &store);
        recover(state.path(), &store);
        assert!(!path.exists() && !proof.exists());
        assert_eq!(fs::read(other).unwrap(), b"unrelated");
        store.check().unwrap();
    }

    #[test]
    fn sync_retries_cleanup_after_access_denial_but_status_and_pull_never_clean() {
        use super::super::{Action, Client};
        let state = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let store = Store {
            encryption: None,
            signing: None,
            path: target.path(),
            id: "demo",
        };
        store.init().unwrap();
        fs::create_dir(project.path().join("notes")).unwrap();
        fs::write(project.path().join(".syncignore"), "*.skip\n").unwrap();
        fs::write(project.path().join("notes/a"), "original").unwrap();
        let client = Client {
            encryption: None,
            signing: None,
            id: store.id,
            state: state.path(),
            project: project.path(),
            target: store.path,
            roots: vec!["notes"],
            rules: None,
            nested_ignore: false,
        };
        client.execute(Action::Sync).unwrap();
        let journal = state.path().join("journal.json");
        let before = fs::read(&journal).unwrap();
        let (writer, path, proof) = interrupted(state.path(), &store);
        drop(writer);
        client.execute(Action::Status).unwrap();
        client.execute(Action::Pull).unwrap();
        assert!(path.exists() && proof.exists());
        #[cfg(windows)]
        let denied = {
            use std::os::windows::fs::OpenOptionsExt;
            File::options()
                .read(true)
                .share_mode(0)
                .open(&path)
                .unwrap()
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        }
        if File::open(&path).is_err() {
            assert_eq!(client.execute(Action::Sync).unwrap().revision, Some(1));
            assert!(path.exists() && proof.exists());
        }
        #[cfg(windows)]
        drop(denied);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(client.execute(Action::Sync).unwrap().revision, Some(1));
        assert!(!path.exists() && !proof.exists());
        assert_eq!(fs::read(journal).unwrap(), before);
    }

    #[test]
    fn preserve_uncertain_files_and_evidence() {
        let state = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let store = Store {
            encryption: None,
            signing: None,
            path: target.path(),
            id: "demo",
        };
        store.init().unwrap();
        let (writer, path, proof) = interrupted(state.path(), &store);
        drop(writer);
        let data = fs::read(&path).unwrap();
        let link = state.path().join("link");
        fs::hard_link(&path, &link).unwrap();
        recover(state.path(), &store);
        assert!(path.exists() && proof.exists());
        fs::remove_file(link).unwrap();
        for bytes in [
            vec![],
            vec![7; BLOCK - 1],
            vec![8; BLOCK],
            vec![7; BLOCK + 6],
        ] {
            fs::write(&path, &bytes).unwrap();
            recover(state.path(), &store);
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert!(proof.exists());
        }
        fs::rename(&path, state.path().join("old")).unwrap();
        fs::write(&path, &data).unwrap();
        recover(state.path(), &store);
        assert_eq!(fs::read(&path).unwrap(), data);
        assert!(proof.exists());
    }
}
