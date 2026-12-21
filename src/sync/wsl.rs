//! Optional transport for a WSL DrvFS mount backed by an existing Windows
//! share. The Windows process receives bytes, never a local source path.
use super::{Error, Result, digest, fail};
use std::path::Path;

const INVALID: Error = Error::Sync("INVALID_WSL_PUBLISHER");
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn valid_target(unc: &str) -> bool {
    let Some(rest) = unc.strip_prefix(r"\\") else {
        return false;
    };
    let parts = rest.split('\\');
    parts.clone().count() >= 3
        && parts
            .into_iter()
            .all(|p| !matches!(p, "." | "..") && crate::selection::validate_name(p).is_ok())
}

fn valid_name(name: &str, hash: &str) -> bool {
    if let Some(slot) = name.strip_suffix(".json") {
        return slot.len() == 16
            && slot.bytes().all(|b| b.is_ascii_digit())
            && slot != "0000000000000000";
    }
    let Some(bundle) = name.strip_suffix(".bundle") else {
        return false;
    };
    if bundle == hash {
        return true;
    }
    matches!(bundle.split_once('-'), Some((prefix, h)) if h == hash &&
        prefix.strip_prefix('g').is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())))
}

#[cfg(target_os = "linux")]
fn windows_path(path: &Path) -> Result<String> {
    let output = std::process::Command::new("/usr/bin/wslpath")
        .arg("-w")
        .arg(path)
        .output()
        .map_err(|_| INVALID)?;
    let s = String::from_utf8(output.stdout).map_err(|_| INVALID)?;
    if !output.status.success() {
        return Err(INVALID);
    }
    Ok(s.trim_end_matches(['\r', '\n']).to_owned())
}

#[cfg(target_os = "linux")]
pub(super) fn publish(path: &Path, id: &str, bytes: &[u8]) -> Result<Option<bool>> {
    use std::{
        env,
        io::Write,
        process::{Command, Stdio},
    };
    let settings = [
        "MERGESYNC_WSL_PUBLISHER",
        "MERGESYNC_WSL_PUBLISHER_SHA256",
        "MERGESYNC_WSL_TARGET",
    ]
    .map(env::var_os);
    if settings.iter().all(Option::is_none) {
        return Ok(None);
    }
    let [Some(exe), Some(pin), Some(target)] = settings else {
        return Err(INVALID);
    };
    let exe = Path::new(&exe);
    let target = target.to_str().ok_or(INVALID)?;
    let parent = path.parent().ok_or(INVALID)?;
    if !valid_target(target) || !parent.is_absolute() || windows_path(parent)? != target {
        return fail("WSL_TARGET_MISMATCH");
    }
    // A trusted, operator-pinned local drive executable is the only program
    // receiving archive data. Do not search PATH or invoke a shell.
    let drive = windows_path(exe)?;
    if !exe.is_absolute()
        || exe.file_name().and_then(|n| n.to_str()) != Some("mergesync.exe")
        || !matches!(drive.as_bytes(), [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic())
        || !pin
            .to_str()
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(INVALID);
    }
    crate::selection::project_directory(exe.parent().ok_or(INVALID)?)?;
    let actual = digest(&super::read(exe)?);
    if !actual.eq_ignore_ascii_case(pin.to_str().ok_or(INVALID)?) {
        return Err(INVALID);
    }
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    let hash = digest(bytes);
    if !valid_name(name, &hash) {
        return Err(INVALID);
    }
    let mut child = Command::new(exe)
        .args(["__wsl-publish", VERSION, target, id, name, &hash])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| INVALID)?;
    let sent = child.stdin.take().ok_or(INVALID)?.write_all(bytes);
    let result = child.wait_with_output()?;
    if sent.is_err() || !result.status.success() {
        return fail("WSL_PUBLICATION_FAILED");
    }
    match result.stdout.as_slice() {
        b"CREATED\n" | b"CREATED\r\n" => Ok(Some(true)),
        b"EXISTS\n" | b"EXISTS\r\n" => Ok(Some(false)),
        _ => fail("WSL_PUBLICATION_FAILED"),
    }
}

#[cfg(windows)]
pub fn receive(args: &[String]) -> Result<bool> {
    use std::io::Read;
    let [version, target, id, name, hash] = args else {
        return Err(INVALID);
    };
    if version != VERSION
        || !valid_target(target)
        || hash.len() != 64
        || !hash.bytes().all(|c| c.is_ascii_hexdigit())
        || !valid_name(name, hash)
    {
        return Err(INVALID);
    }
    super::validate_id(id)?;
    let path = Path::new(target);
    for parent in path.ancestors().take_while(|p| p.file_name().is_some()) {
        crate::selection::directory(parent)?;
    }
    let store = super::Store {
        path,
        id,
        encryption: None,
        signing: None,
    };
    let signed = store.transport_is_signed()?;
    let mut bytes = Vec::new();
    std::io::stdin().lock().read_to_end(&mut bytes)?;
    if digest(&bytes) != *hash {
        return fail("WSL_PAYLOAD_MISMATCH");
    }
    if name.ends_with(".json") {
        let item: super::Revision = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        let valid = match (item.schema, item.mode.as_str(), item.proof.is_some()) {
            (2, super::MODE, false) => !signed,
            (3, "SIGNED_PLAINTEXT", true) => signed,
            _ => false,
        };
        if item.project != *id || !valid {
            return Err(INVALID);
        }
    }
    if store.transport_is_signed()? != signed {
        return Err(INVALID);
    }
    super::save(&path.join(name), &bytes, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn publisher_accepts_only_archive_objects_under_a_named_share_directory() {
        let hash = "a".repeat(64);
        assert!(valid_target(r"\\host\share\test"));
        for bad in [
            r"C:\local",
            r"\\host\share",
            r"\\?\C:\temp",
            r"\\host\share\..\unauthorized",
            r"\\host\share\test:other",
            r"\\.\pipe\lab",
        ] {
            assert!(!valid_target(bad), "{bad}");
        }
        assert!(valid_name("0000000000000001.json", &hash));
        assert!(valid_name(&format!("g2-{hash}.bundle"), &hash));
        for bad in [
            "mergesync.json",
            "../0000000000000001.json",
            r"..\file",
            "g-0.bundle",
            "1.json",
            "file.bundle",
            "0000000000000000.json",
        ] {
            assert!(!valid_name(bad, &hash), "{bad}");
        }
    }
}
