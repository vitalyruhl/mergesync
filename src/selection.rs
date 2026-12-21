mod inventory;
use crate::{Error, FileStatus, Selection, Status, rules::NameRules};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use inventory::Entry;
pub(crate) use inventory::{Inventory, Reference};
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

pub(crate) fn directory(path: &Path) -> Result<(), Error> {
    if !checked(fs::symlink_metadata(path)?)?.is_dir() {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

// Inspect the opened handle as well as the directory entry. A hard link
// could otherwise expose bytes from outside the approved tree.
pub(crate) fn open_single_file(path: &Path) -> Result<File, Error> {
    open_checked(path, false)
}

fn open_checked(path: &Path, _edit_attributes: bool) -> Result<File, Error> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        if _edit_attributes {
            // FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES. No content writes.
            options.access_mode(0x80 | 0x100);
        }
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

#[cfg(windows)]
pub(crate) fn clear_scratch_readonly(path: &Path) -> Result<(), Error> {
    let file = open_checked(path, true)?;
    let mut permissions = file.metadata()?.permissions();
    if permissions.readonly() {
        #[allow(
            clippy::permissions_set_readonly_false,
            reason = "Windows-only DOS read-only attribute on a checked temporary Git file"
        )]
        permissions.set_readonly(false);
        file.set_permissions(permissions)?;
    }
    Ok(())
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

pub(crate) fn validate_name(name: &str) -> Result<(), Error> {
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

pub(crate) const SAVE_MARKER: &str = ".mergesync-save";

fn reject_checkout(dir: &Path) -> Result<(), Error> {
    // Fail closed rather than treating a newly marked directory as deleted.
    match fs::symlink_metadata(dir.join(SAVE_MARKER)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
        Ok(_) => return Err(Error::UnsafePath),
    }
    match fs::symlink_metadata(dir.join(".git")) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(_) => Err(Error::UnsafePath),
    }
}

pub(super) fn approved_roots<'a>(
    project: &Path,
    roots: &[&'a str],
    filters: &NameRules,
) -> Result<Vec<&'a str>, Error> {
    check_roots(project, roots, filters, None)
}

// Only a fresh ordinary setup may plan missing components. A disappeared
// selection must never turn into an empty snapshot during a normal scan.
pub(crate) fn plan_roots(
    project: &Path,
    roots: &[&str],
    extra: Option<&Path>,
    nested: bool,
) -> Result<Vec<String>, Error> {
    let json = extra.map(local_rules).transpose()?;
    let filters = NameRules::load(json.as_deref(), nested)?;
    let mut missing = Vec::new();
    check_roots(project, roots, &filters, Some(&mut missing))?;
    Ok(missing)
}

pub(crate) fn create_roots(project: &Path, missing: &[String]) -> Result<(), Error> {
    for name in missing {
        let path = project.join(name);
        let parent = path.parent().ok_or(Error::UnsafePath)?;
        project_directory(parent)?;
        if parent != project {
            reject_checkout(parent)?;
        }
        fs::create_dir(&path)?;
        directory(&path)?;
        reject_checkout(&path)?;
    }
    Ok(())
}

fn check_roots<'a>(
    project: &Path,
    roots: &[&'a str],
    filters: &NameRules,
    mut missing: Option<&mut Vec<String>>,
) -> Result<Vec<&'a str>, Error> {
    let mut approved = Vec::new();
    let mut planned = std::collections::BTreeMap::new();
    for &root in roots {
        let mut current = project.to_owned();
        let mut absent = false;
        for part in root.split('/') {
            validate_name(part)?;
            let lower = part.to_lowercase();
            if lower == ".syncignore"
                || filters.excluded.matches(&lower)
                || filters.sensitive.matches(&lower)
            {
                return Err(Error::UnsafePath);
            }
            // Require exact spelling even on case-insensitive filesystems. This
            // also prevents short-name aliases from bypassing name checks.
            let mut found = false;
            if !absent {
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
            }
            current.push(part);
            if !found {
                let paths = missing.as_deref_mut().ok_or(Error::UnsafePath)?;
                if !absent {
                    match fs::symlink_metadata(&current) {
                        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                        Err(e) => return Err(e.into()),
                        Ok(_) => return Err(Error::UnsafePath),
                    }
                }
                absent = true;
                let name = current
                    .strip_prefix(project)
                    .map_err(|_| Error::UnsafePath)?
                    .to_str()
                    .ok_or(Error::UnsafePath)?
                    .replace('\\', "/");
                match planned.insert(name.to_lowercase(), name.clone()) {
                    Some(previous) if previous != name => return Err(Error::UnsafePath),
                    None => paths.push(name),
                    _ => {}
                }
                continue;
            }
            directory(&current)?;
            reject_checkout(&current)?;
        }
        approved.push(root);
    }
    approved.sort_unstable();
    approved.dedup();
    Ok(approved)
}

pub(super) fn local_rules(path: &Path) -> Result<String, Error> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Error::UnsafePath)?;
    validate_name(name)?;
    let parent = path.parent().ok_or(Error::UnsafePath)?;
    let dir = project_directory(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })?;
    read_policy(&dir.join(name))
}

fn read_policy(path: &Path) -> Result<String, Error> {
    let metadata = checked(fs::symlink_metadata(path)?)?;
    const LIMIT: u64 = 1024 * 1024;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return Err(Error::InvalidPolicy);
    }
    let mut bytes = Vec::new();
    open_single_file(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(Error::InvalidPolicy);
    }
    String::from_utf8(bytes).map_err(|_| Error::InvalidPolicy)
}

pub(super) fn policy(project: &Path) -> Result<Option<Gitignore>, Error> {
    let source = match read_policy(&project.join(".syncignore")) {
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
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

/// Diagnostics observe the same traversal as synchronization. No additional
/// lookups are authorized by policy exclusions or by text found in a file.
pub(crate) fn scan(
    project: &Path,
    roots: &[&str],
    extra: Option<&Path>,
    nested: bool,
    mut inventory: Option<&mut Inventory>,
) -> Result<Status, Error> {
    let project = project_directory(project)?;
    let json = extra.map(local_rules).transpose()?;
    let names = NameRules::load(json.as_deref(), nested)?;
    let mut result = Status {
        selection: Selection::NeedsRoots,
        files: Vec::new(),
    };
    if roots.is_empty() {
        return Ok(result);
    }
    let approved = approved_roots(&project, roots, &names)?;
    // Validate every named root first. A selected ancestor already covers the
    // entire subtree, including any pruned directory encountered on the way.
    let top_level: Vec<_> = approved
        .iter()
        .copied()
        .filter(|root| {
            !root
                .match_indices('/')
                .any(|(i, _)| approved.binary_search(&&root[..i]).is_ok())
        })
        .collect();
    let Some(policy) = policy(&project)? else {
        result.selection = Selection::NeedsPolicy;
        if let Some(review) = inventory {
            review.directories = top_level.len();
        }
        return Ok(result);
    };
    result.files = discover(
        &project,
        &top_level,
        &policy,
        &names,
        inventory.as_deref_mut(),
    )?;
    result.selection = Selection::Ready;
    if let Some(review) = inventory {
        review.filters = names;
    }
    Ok(result)
}

fn discover(
    project: &Path,
    roots: &[&str],
    rules: &Gitignore,
    filters: &NameRules,
    mut inventory: Option<&mut Inventory>,
) -> Result<Vec<FileStatus>, Error> {
    let mut files = Vec::new();
    let mut pending = Vec::new();
    for &root in roots {
        // A negated child cannot reopen an excluded parent.
        if !Path::new(root)
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .any(|parent| rules.matched(parent, true).is_ignore())
        {
            pending.push(root.to_owned());
        } else if let Some(review) = inventory.as_deref_mut() {
            review.directories += 1;
        }
    }
    while let Some(dir) = pending.pop() {
        if let Some(review) = inventory.as_deref_mut() {
            review.record(&dir, Entry::Directory);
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
            let filtered = (lower == ".syncignore" && (!meta.is_file() || name != ".syncignore"))
                || filters.excluded.matches(&lower);
            if filtered || rules.matched(&path, meta.is_dir()).is_ignore() {
                if let Some(review) = inventory.as_deref_mut() {
                    if meta.is_dir() {
                        review.directories += 1;
                    } else if filtered || filters.sensitive.matches(&lower) {
                        review.filtered += 1;
                    } else {
                        review.unlisted += 1;
                        review.record(&path, Entry::Unlisted);
                    }
                }
                continue;
            }
            if filters.sensitive.matches(&lower) {
                return Err(Error::SensitiveFile);
            }
            if meta.is_dir() {
                reject_checkout(&entry.path())?;
                pending.push(path);
            } else {
                if let Some(review) = inventory.as_deref_mut() {
                    review.record(&path, Entry::Selected);
                }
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

// Both classic and post-quantum age identities share this private prefix.
const KEY_MARKERS: [&[u8]; 2] = [b"PRIVATE KEY-----", b"AGE-SECRET-KEY-"];

pub(super) fn contains_private_key_marker(bytes: &[u8]) -> bool {
    KEY_MARKERS
        .iter()
        .any(|marker| bytes.windows(marker.len()).any(|part| part == *marker))
}

fn digest(mut file: File) -> Result<String, Error> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 16384];
    // Carry a partial key header across read boundaries.
    let overlap = KEY_MARKERS.iter().map(|m| m.len() - 1).max().unwrap();
    let mut prefix = 0;
    loop {
        let size = file.read(&mut buffer[prefix..])?;
        if size == 0 {
            break;
        }
        let end = prefix + size;
        if contains_private_key_marker(&buffer[..end]) {
            return Err(Error::SensitiveFile);
        }
        hash.update(&buffer[prefix..end]);
        prefix = end.min(overlap);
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
