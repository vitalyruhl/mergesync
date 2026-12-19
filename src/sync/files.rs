use super::{
    Error, Files, INVALID, Result, digest, fail,
    store::{read, save},
};
use crate::{
    Selection, selected_status,
    selection::{directory, validate_name},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};

pub(super) fn snapshot(
    dir: &Path,
    roots: &[&str],
    rules: Option<&Path>,
    nested: bool,
) -> Result<Files> {
    let status = selected_status(dir, roots, rules, nested)?;
    if status.selection != Selection::Ready {
        return fail("SELECTION_REQUIRED");
    }
    let mut files = Files::new();
    for file in status.files {
        let bytes = read(&dir.join(&file.path))?;
        if digest(&bytes) != file.sha256 {
            return fail("SOURCE_CHANGED");
        }
        files.insert(file.path, bytes);
    }
    Ok(files)
}

// Reject invalid names before even materializing a path in private staging.
// Running discovery again checks exclusions, case, nested roots and key markers.
pub(super) fn validate(
    state: &Path,
    project: &Path,
    roots: &[&str],
    rules: Option<&Path>,
    nested: bool,
    files: &Files,
) -> Result<()> {
    validate_snapshot(state, project, roots, rules, nested, files)?;
    check_spelling(project, files)
}

pub(super) fn validate_snapshot(
    state: &Path,
    project: &Path,
    roots: &[&str],
    rules: Option<&Path>,
    nested: bool,
    files: &Files,
) -> Result<()> {
    let tmp = tempfile::tempdir_in(state)?;
    let dir = tmp.path();
    fs::write(dir.join(".syncignore"), read(&project.join(".syncignore"))?)?;
    for root in roots {
        for component in root.split('/') {
            validate_name(component)?;
        }
        fs::create_dir_all(dir.join(root))?;
    }
    for (name, data) in files {
        for part in name.split('/') {
            validate_name(part)?;
        }
        if !roots
            .iter()
            .any(|root| name.strip_prefix(root).is_some_and(|s| s.starts_with('/')))
        {
            return Err(Error::UnsafePath);
        }
        let dest = dir.join(name);
        fs::create_dir_all(dest.parent().ok_or(INVALID)?)?;
        if !save(&dest, data, false)? {
            return Err(Error::UnsafePath);
        }
    }
    if snapshot(dir, roots, rules, nested)? != *files {
        return fail("SCOPE_CHANGED");
    }
    Ok(())
}

// Private staging cannot see excluded neighbors in the live checkout.
// Check every destination before applying any file, including directory
// components that Windows might resolve to a different case or short name.
fn check_spelling(project: &Path, files: &Files) -> Result<()> {
    let mut listings = BTreeMap::new();
    for path in files.keys() {
        let mut parent = project.to_owned();
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let names = match listings.entry(parent.clone()) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => {
                    directory(&parent)?;
                    let mut names = BTreeMap::new();
                    for child in fs::read_dir(&parent)? {
                        let name = child?.file_name().to_string_lossy().into_owned();
                        let key = name.to_lowercase();
                        names
                            .entry(key)
                            .and_modify(|previous: &mut String| previous.clear())
                            .or_insert(name);
                    }
                    e.insert(names)
                }
            };
            parent.push(part);
            match names.get(&part.to_lowercase()) {
                Some(actual) if actual != part => return Err(Error::UnsafePath),
                None if parent.try_exists()? => return Err(Error::UnsafePath),
                None => break,
                Some(_) if parts.peek().is_some() => directory(&parent)?,
                Some(_) => {}
            }
        }
    }
    Ok(())
}

pub(super) fn apply(dir: &Path, before: &Files, after: &Files) -> Result<()> {
    // All incoming paths have already passed selection in private staging.
    // Avoid overwriting changes made while downloading or merging.
    check_spelling(dir, before)?;
    for (name, data) in after {
        if before.get(name) == Some(data) {
            continue;
        }
        let dest = dir.join(name);
        let mut current = dir.to_owned();
        for part in name.split('/').take(name.matches('/').count()) {
            current.push(part);
            match fs::create_dir(&current) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => directory(&current)?,
                Err(e) => return Err(e.into()),
            }
        }
        let old = before.get(name);
        if let Some(old) = old
            && read(&dest)? != *old
        {
            return fail("SOURCE_CHANGED");
        }
        if !save(&dest, data, old.is_some())? {
            return fail("SOURCE_CHANGED");
        }
    }
    for (name, data) in before {
        if !after.contains_key(name) {
            let path = dir.join(name);
            if read(&path)? != *data {
                return fail("SOURCE_CHANGED");
            }
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn text_merge(state: &Path, base: &[u8], local: &[u8], remote: &[u8]) -> Result<Vec<u8>> {
    let dir = tempfile::tempdir_in(state)?;
    for (name, data) in [("base", base), ("local", local), ("remote", remote)] {
        if data.contains(&0) || std::str::from_utf8(data).is_err() {
            return fail("CONFLICT");
        }
        fs::write(dir.path().join(name), data)?;
    }
    let output = Command::new("git")
        .current_dir(dir.path())
        .args(["merge-file", "--stdout", "local", "base", "remote"])
        .output()?;
    if !output.status.success() {
        return fail("CONFLICT");
    }
    Ok(output.stdout)
}

pub(super) fn merge(state: &Path, base: &Files, local: &Files, remote: &Files) -> Result<Files> {
    // Both clients dropped a common path. Different additions could be
    // incompatible renames or a rename vs. deletion, even after a content edit.
    if base
        .keys()
        .any(|name| !local.contains_key(name) && !remote.contains_key(name))
        && local.keys().chain(remote.keys()).any(|name| {
            !base.contains_key(name) && local.contains_key(name) != remote.contains_key(name)
        })
    {
        return fail("CONFLICT");
    }
    let paths: BTreeSet<_> = base
        .keys()
        .chain(local.keys())
        .chain(remote.keys())
        .collect();
    let mut result = Files::new();
    for name in paths {
        let (old, left, right) = (base.get(name), local.get(name), remote.get(name));
        let next = if left == right || right == old {
            left.cloned()
        } else if left == old {
            right.cloned()
        } else if let (Some(b), Some(l), Some(r)) = (old, left, right) {
            Some(text_merge(state, b, l, r)?)
        } else {
            return fail("CONFLICT");
        };
        if let Some(data) = next {
            result.insert(name.clone(), data);
        }
    }
    Ok(result)
}
