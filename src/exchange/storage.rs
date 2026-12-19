//! Paths and atomic publication for local directories.
use super::*;
use std::io::{Read, Write};
use tempfile::{NamedTempFile, TempDir};

pub(super) fn root(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err(Error::UnsafePath);
    }
    selection::project_directory(path)
}

pub(super) fn fresh(path: &Path) -> Result<PathBuf> {
    let parent = root(path.parent().ok_or(Error::UnsafePath)?)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Error::UnsafePath)?;
    selection::validate_name(name)?;
    let target = parent.join(name);
    match fs::symlink_metadata(&target) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(target),
        Err(err) => Err(err.into()),
        Ok(_) => Err(Error::Sync("EXCHANGE_DESTINATION_EXISTS")),
    }
}

fn normalized(path: &Path) -> Result<PathBuf> {
    let resolved = if path.exists() {
        path.canonicalize()?
    } else {
        path.parent()
            .ok_or(Error::UnsafePath)?
            .canonicalize()?
            .join(path.file_name().ok_or(Error::UnsafePath)?)
    };
    Ok(PathBuf::from(
        resolved.to_str().ok_or(Error::UnsafePath)?.to_lowercase(),
    ))
}

pub(super) fn separate(a: &Path, b: &Path) -> Result<()> {
    let (a, b) = (normalized(a)?, normalized(b)?);
    if a.starts_with(&b) || b.starts_with(&a) {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

pub(super) fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    selection::open_single_file(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() > limit {
        return Err(LIMIT);
    }
    Ok(data)
}

pub(super) fn signing_key(state: &Path) -> Result<SigningKey> {
    let file = selection::open_single_file(&state.join("publisher.key"))?;
    private(&file.metadata()?)?;
    if file.metadata()?.len() != 32 {
        return Err(INVALID);
    }
    let mut seed = zeroize::Zeroizing::new([0; 32]);
    (&file).read_exact(&mut *seed)?;
    Ok(SigningKey::from_bytes(&seed))
}

// Windows installs an owner-only ACL when the state directory is created.
pub(super) fn private(_meta: &fs::Metadata) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if _meta.mode() & 0o077 != 0 || _meta.uid() != unsafe { libc::geteuid() } {
            return Err(Error::Sync("EXCHANGE_STATE_PERMISSIONS"));
        }
    }
    Ok(())
}

pub(super) fn save(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let parent = path.parent().ok_or(Error::UnsafePath)?;
    let mut stage = NamedTempFile::new_in(parent)?;
    stage.write_all(bytes)?;
    stage.as_file().sync_all()?;
    if replace {
        stage.persist(path)
    } else {
        stage.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    sync_directory(parent)
}

fn sync_directory(_parent: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(_parent)?.sync_all()?;
    Ok(())
}

pub(super) fn stage(target: &Path) -> Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    Ok(builder
        .prefix("exchange-")
        .tempdir_in(target.parent().ok_or(Error::UnsafePath)?)?)
}

pub(super) fn install(stage: TempDir, target: &Path) -> Result<()> {
    sync_directory(stage.path())?;
    rename_fresh(stage.path(), target)?;
    let _ = stage.keep();
    sync_directory(target.parent().ok_or(Error::UnsafePath)?)
}

#[cfg(windows)]
fn rename_fresh(from: &Path, to: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    // Both strings are live and NUL-terminated. No REPLACE_EXISTING flag.
    if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn rename_fresh(from: &Path, to: &Path) -> Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c = |path: &Path| CString::new(path.as_os_str().as_bytes()).map_err(|_| Error::UnsafePath);
    let (from, to) = (c(from)?, c(to)?);
    // Both pointers remain valid for the duration of the system call.
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn rename_fresh(_: &Path, _: &Path) -> Result<()> {
    Err(Error::Sync("EXCHANGE_PLATFORM_UNSUPPORTED"))
}
