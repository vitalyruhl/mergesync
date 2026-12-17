use super::{DENIED, Result, fail};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn root() -> Result<PathBuf> {
    Ok(PathBuf::from("/etc/mergesync"))
}
pub(super) fn invoke(request: &str) -> Result<()> {
    let helper = Path::new("/usr/local/libexec/mergesync-approval");
    if !cfg!(target_os = "linux") {
        return fail("UNSUPPORTED_PLATFORM");
    }
    if !helper.try_exists()? {
        return fail("APPROVAL_HELPER_MISSING");
    }
    for p in helper.ancestors() {
        let meta = fs::symlink_metadata(p)?;
        if meta.uid() != 0 || meta.mode() & 0o022 != 0 || meta.is_symlink() {
            return Err(DENIED);
        }
    }
    let status = Command::new("/usr/bin/sudo")
        .args(["-k", "--"])
        .arg(helper)
        .arg(request)
        .current_dir("/")
        .status()?;
    if !status.success() {
        return Err(DENIED);
    }
    Ok(())
}

pub(super) fn caller(_: u32) -> Result<String> {
    let dir = fs::symlink_metadata(root()?)?;
    if unsafe { libc::geteuid() } != 0 || dir.uid() != 0 || dir.mode() & 0o022 != 0 || !dir.is_dir()
    {
        return Err(DENIED);
    }
    let uid = std::env::var("SUDO_UID")
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or(DENIED)?;
    Ok(uid.to_string())
}
pub(super) fn create(dir: &Path, user: &str) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    restrict(dir, user)
}
pub(super) fn restrict(path: &Path, user: &str) -> Result<()> {
    let (mode, access) = if path.is_dir() {
        (0o700, "rx")
    } else {
        (0o600, "r")
    };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    let status = Command::new("/usr/bin/setfacl")
        .env_clear()
        .args(["-m", &format!("u:{user}:{access}"), "--"])
        .arg(path)
        .status()?;
    if !status.success() {
        return Err(DENIED);
    }
    Ok(())
}
