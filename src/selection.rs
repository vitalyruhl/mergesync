use crate::{Error, FileStatus};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

fn checked(metadata: Metadata) -> Result<Metadata, Error> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and other reparse points are not necessarily symlinks.
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(Error::UnsafePath);
        }
    }
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(Error::UnsafePath);
    }
    Ok(metadata)
}

fn directory(path: &Path) -> Result<(), Error> {
    if !checked(fs::symlink_metadata(path)?)?.is_dir() {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

// Inspect the opened handle as well as the directory entry. A hard link
// could otherwise expose bytes from outside the approved tree.
fn open_single_file(path: &Path) -> Result<File, Error> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = checked(file.metadata()?)?;
    if !metadata.is_file() {
        return Err(Error::UnsafePath);
    }
    #[cfg(windows)]
    if winapi_util::file::information(&file)?.number_of_links() != 1 {
        return Err(Error::UnsafePath);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(Error::UnsafePath);
        }
    }
    Ok(file)
}

pub(super) fn project_directory(path: &Path) -> Result<PathBuf, Error> {
    if path.as_os_str().is_empty() || path.components().any(|c| c == Component::ParentDir) {
        return Err(Error::UnsafePath);
    }
    let absolute = std::path::absolute(path)?;
    #[cfg(windows)]
    if !matches!(absolute.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
    {
        return Err(Error::UnsafePath);
    }
    for ancestor in absolute.ancestors() {
        if let Some(name) = ancestor.file_name() {
            validate_name(name.to_str().ok_or(Error::UnsafePath)?)?;
        }
    }
    // Check from the volume down so no lookup crosses a directory link.
    let parents: Vec<_> = absolute.ancestors().collect();
    for ancestor in parents.into_iter().rev() {
        directory(ancestor)?;
    }
    Ok(absolute)
}

fn validate_name(name: &str) -> Result<(), Error> {
    let lower = name.to_lowercase();
    let stem = lower.split('.').next().unwrap().trim_end();
    let device = stem
        .strip_prefix("com")
        .or_else(|| stem.strip_prefix("lpt"));
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || lower == ".git"
        || matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        || matches!(
            device,
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

fn excluded(name: &str) -> bool {
    matches!(
        name,
        ".temp"
            | ".cache"
            | "target"
            | "build"
            | "dist"
            | "node_modules"
            | ".venv"
            | ".syncignore"
            | ".ssh"
            | ".aws"
            | ".gnupg"
            | ".vscode"
            | "vector_store"
            | "index"
            | "indexes"
    ) || [
        ".db",
        ".db-wal",
        ".db-shm",
        ".sqlite",
        ".sqlite3",
        ".sqlite-wal",
        ".sqlite-shm",
        ".tmp",
        ".lock",
        ".log",
        ".swp",
        ".faiss",
        ".hnsw",
        "~",
    ]
    .iter()
    .any(|s| name.ends_with(s))
}

fn sensitive(name: &str) -> bool {
    matches!(
        name,
        ".env"
            | "credentials"
            | "credentials.json"
            | "token"
            | "tokens"
            | "token.json"
            | "tokens.json"
            | "id_rsa"
            | "id_dsa"
            | "id_ecdsa"
            | "id_ed25519"
            | ".netrc"
            | ".git-credentials"
            | ".npmrc"
    ) || name.starts_with(".env.")
        || [".key", ".pem", ".pfx", ".p12", ".ppk", ".kdbx", ".jks"]
            .iter()
            .any(|s| name.ends_with(s))
}

fn reject_checkout(dir: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(dir.join(".git")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(_) => Err(Error::UnsafePath),
    }
}

pub(super) fn approved_roots<'a>(project: &Path, roots: &[&'a str]) -> Result<Vec<&'a str>, Error> {
    let mut approved = Vec::new();
    for &root in roots {
        let mut current = project.to_owned();
        for part in root.split('/') {
            validate_name(part)?;
            let lower = part.to_lowercase();
            if excluded(&lower) || sensitive(&lower) {
                return Err(Error::UnsafePath);
            }
            // Require exact spelling even on case-insensitive filesystems. This
            // also prevents short-name aliases from bypassing name checks.
            let mut found = false;
            for child in fs::read_dir(&current)? {
                let name = child?.file_name();
                if let Some(name) = name.to_str()
                    && name.to_lowercase() == lower
                {
                    if found || name != part {
                        return Err(Error::UnsafePath);
                    }
                    found = true;
                }
            }
            if !found {
                return Err(Error::UnsafePath);
            }
            current.push(part);
            directory(&current)?;
            reject_checkout(&current)?;
        }
        approved.push(root);
    }
    approved.sort_unstable();
    approved.dedup();
    Ok(approved)
}

pub(super) fn policy(project: &Path) -> Result<Option<Gitignore>, Error> {
    let path = project.join(".syncignore");
    let metadata = match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => checked(other?)?,
    };
    const LIMIT: u64 = 1024 * 1024;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err(Error::InvalidPolicy);
    }
    let mut bytes = Vec::new();
    open_single_file(&path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::InvalidPolicy);
    }
    let source = std::str::from_utf8(&bytes).map_err(|_| Error::InvalidPolicy)?;
    let mut builder = GitignoreBuilder::new(".");
    builder.allow_unclosed_class(false);
    for line in source.trim_start_matches('\u{feff}').lines() {
        let line = line.trim_end_matches(' ');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let pattern = line.strip_prefix('!').unwrap_or(line);
        if matches!(pattern, "" | "/")
            || pattern.contains("//")
            || pattern.contains(['\\', ':', '{', '}', '\0'])
            || pattern.split('/').any(|part| matches!(part, "." | ".."))
        {
            return Err(Error::InvalidPolicy);
        }
        builder
            .add_line(None, line)
            .map_err(|_| Error::InvalidPolicy)?;
    }
    let rules = builder.build().map_err(|_| Error::InvalidPolicy)?;
    Ok((!rules.is_empty()).then_some(rules))
}

pub(super) fn discover(
    project: &Path,
    roots: &[&str],
    rules: &Gitignore,
) -> Result<Vec<FileStatus>, Error> {
    let mut files = Vec::new();
    let mut pending = Vec::new();
    let mut seen = BTreeSet::new();
    for &root in roots {
        // A negated child cannot reopen an excluded parent.
        if !Path::new(root)
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .any(|parent| rules.matched(parent, true).is_ignore())
        {
            pending.push(root.to_owned());
        }
    }
    while let Some(dir) = pending.pop() {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let mut names = BTreeSet::new();
        let mut entries = fs::read_dir(project.join(&dir))?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| Error::UnsafePath)?;
            validate_name(&name)?;
            let lower = name.to_lowercase();
            if !names.insert(lower.clone()) {
                return Err(Error::UnsafePath);
            }
            let meta = checked(fs::symlink_metadata(entry.path())?)?;
            let path = format!("{dir}/{name}");
            if excluded(&lower) || rules.matched(&path, meta.is_dir()).is_ignore() {
                continue;
            }
            if sensitive(&lower) {
                return Err(Error::SensitiveFile);
            }
            if meta.is_dir() {
                reject_checkout(&entry.path())?;
                pending.push(path);
            } else {
                files.push(FileStatus {
                    path,
                    sha256: digest(open_single_file(&entry.path())?)?,
                });
            }
        }
    }
    files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

fn digest(mut file: File) -> Result<String, Error> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 16384];
    // Carry a partial key header across read boundaries.
    const MARKER: &[u8] = b"PRIVATE KEY-----";
    let mut prefix = 0;
    loop {
        let size = file.read(&mut buffer[prefix..])?;
        if size == 0 {
            break;
        }
        let end = prefix + size;
        if buffer[..end].windows(MARKER.len()).any(|s| s == MARKER) {
            return Err(Error::SensitiveFile);
        }
        hash.update(&buffer[prefix..end]);
        prefix = end.min(MARKER.len() - 1);
        buffer.copy_within(end - prefix..end, 0);
    }
    Ok(hex_digest(hash))
}

pub(super) fn hex_digest(hash: Sha256) -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(&mut hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}
