//! OS authorization is local to a canonical checkout. Never read the
//! authoritative policy location from the environment or project files.
use super::{Error, Result, config::Profile, digest, fail, read, selection};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{IsTerminal, Write},
    path::{Path, PathBuf},
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

#[cfg(windows)]
pub(crate) fn private_exchange_state(dir: &Path) -> Result<()> {
    windows::private_exchange_state(dir)
}
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;

const DENIED: Error = Error::Sync("AUTHORIZATION_DENIED");
const STALE: Error = Error::Sync("POLICY_CHANGED");
const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: String,
    caller: u32,
    key: String,
    previous: Option<String>,
    operation: String,
    change: Change,
}
#[derive(Serialize, Deserialize)]
enum Change {
    Authorize,
    Protect(Box<Profile>),
    Disable,
}

fn policy_dir(key: &str) -> Result<PathBuf> {
    if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(DENIED);
    }
    Ok(platform::root()?.join(key))
}

fn key(project: &Path) -> Result<String> {
    let path = project.canonicalize()?;
    let name = path.to_str().ok_or(Error::UnsafePath)?;
    #[cfg(windows)]
    let name = name.to_lowercase();
    Ok(digest(name.as_bytes()))
}

pub(super) fn path(project: &Path) -> Result<PathBuf> {
    Ok(policy_dir(&key(project)?)?.join("config.json"))
}

fn current(dir: &Path) -> Result<Option<String>> {
    if !dir.try_exists()? {
        return Ok(None);
    }
    selection::directory(dir)?;
    let path = dir.join("config.json");
    if !path.try_exists()? {
        return Ok(None);
    }
    Ok(Some(digest(&read(&path)?)))
}

pub(super) fn active(project: &Path) -> Result<bool> {
    let dir = policy_dir(&key(project)?)?;
    if !dir.try_exists()? {
        return Ok(false);
    }
    selection::directory(&dir)?;
    // A missing file in an enrolled directory is not an implicit opt-out.
    let bytes = read(&dir.join("config.json")).map_err(|_| Error::Sync("INVALID_POLICY"))?;
    Ok(bytes != b"disabled")
}

pub(super) fn authorize(profile: &Profile, op: &str) -> Result<()> {
    if profile.require_uac {
        request(profile, op, Change::Authorize)?;
    }
    Ok(())
}

pub(super) fn protect(profile: &Profile, op: &str) -> Result<()> {
    request(profile, op, Change::Protect(Box::new(profile.clone())))
}

pub(super) fn disable(profile: &Profile) -> Result<()> {
    request(profile, "disable", Change::Disable)
}

fn request(profile: &Profile, op: &str, change: Change) -> Result<()> {
    if !std::io::stdin().is_terminal() {
        return fail("AUTHORIZATION_REQUIRED");
    }
    let key = key(&profile.project)?;
    let dir = policy_dir(&key)?;
    let previous = current(&dir)?;
    if profile.policy_hash != previous.clone().filter(|v| *v != digest(b"disabled")) {
        return Err(STALE);
    }
    let expected = match &change {
        Change::Protect(p) => Some(digest(&super::encode(p)?)),
        Change::Disable => Some(digest(b"disabled")),
        Change::Authorize => previous.clone(),
    };
    let req = Request {
        version: VERSION.into(),
        caller: std::process::id(),
        key,
        previous,
        operation: op.into(),
        change,
    };
    let encoded = super::encode(&req)?
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if encoded.len() > 28000 {
        return fail("PROFILE_TOO_LARGE");
    }
    eprintln!(
        "MergeSync approval requested for {op} in {} ({})",
        profile.project.display(),
        profile.id
    );
    if let Some(remote) = &profile.remote {
        eprintln!("Target {}", remote.target.display());
    }
    platform::invoke(&encoded)?;
    if current(&dir)? != expected {
        return Err(STALE);
    }
    Ok(())
}

fn unpack(hex: &str) -> Result<Request> {
    if hex.len() > 28000
        || !hex.len().is_multiple_of(2)
        || !hex.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(DENIED);
    }
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| DENIED))
        .collect::<Result<Vec<_>>>()?;
    let req: Request = serde_json::from_slice(&bytes).map_err(|_| DENIED)?;
    if req.version != VERSION || req.operation.len() > 80 {
        return Err(DENIED);
    }
    Ok(req)
}

/// The helper accepts only a fixed-size directory key and typed payload.
/// Never resolve or execute any project path supplied by the caller.
pub fn helper() -> Result<()> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() != 2 {
        return Err(DENIED);
    }
    let req = unpack(args[1].to_str().ok_or(DENIED)?)?;
    let root = platform::root()?;
    selection::directory(&root)?;
    let dir = policy_dir(&req.key)?;
    let user = platform::caller(req.caller)?;
    if current(&dir)? != req.previous {
        return Err(STALE);
    }
    let bytes = match req.change {
        Change::Authorize if req.previous.is_some() => return Ok(()),
        Change::Disable if req.previous.is_some() => b"disabled".to_vec(),
        Change::Protect(p) if p.require_uac => super::encode(&p)?,
        _ => return Err(DENIED),
    };
    if !dir.try_exists()? {
        platform::create(&dir, &user)?;
    }
    selection::directory(&dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("policy.lock"))?;
    lock.try_lock().map_err(|_| STALE)?;
    if current(&dir)? != req.previous {
        return Err(STALE);
    }
    let mut tmp = tempfile::Builder::new()
        .prefix("policy-")
        .tempfile_in(&dir)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    platform::restrict(tmp.path(), &user)?;
    tmp.persist(dir.join("config.json")).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn privileged_protocol_rejects_bad_requests_and_path_components() {
        for value in ["../bad", "", "000", "GG", "é", "deadbeef"] {
            assert!(unpack(value).is_err());
            assert!(policy_dir(value).is_err());
        }
        assert!(policy_dir(&".".repeat(64)).is_err());
    }
}
