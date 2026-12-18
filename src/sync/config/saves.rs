//! One-way local copies use the same policy and binary-safe reads as sync.
use super::*;
use crate::sync::{Files, files};
use serde_json::{Value, json};

fn absolute_local(project: &Path, path: &Path) -> Result<PathBuf> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(Error::UnsafePath);
    }
    let path = std::path::absolute(project.join(path))?;
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
    {
        return Err(Error::UnsafePath);
    }
    for p in path.ancestors() {
        if let Some(name) = p.file_name() {
            selection::validate_name(name.to_str().ok_or(Error::UnsafePath)?)?;
        }
    }
    Ok(path)
}

// Walk from the volume down. Do not query or open the configured remote.
fn existing_parent(path: &Path) -> Result<PathBuf> {
    let mut parent = None;
    for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        match fs::symlink_metadata(dir) {
            Ok(_) => {
                selection::directory(dir)?;
                if marker(dir, "mergesync.json")?
                    || (dir != path && marker(dir, selection::SAVE_MARKER)?)
                {
                    return Err(Error::UnsafePath);
                }
                parent = Some(dir.to_owned());
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    parent.ok_or(Error::UnsafePath)
}

impl Profile {
    fn saved_files(&self, source: &Path) -> Result<(String, Files)> {
        let path = absolute_local(&self.project, source)?;
        let relative = path
            .strip_prefix(&self.project)
            .map_err(|_| Error::UnsafePath)?;
        let root = relative
            .to_str()
            .ok_or(Error::UnsafePath)?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if !self.roots.iter().any(|r| Path::new(&root).starts_with(r)) {
            return fail("UNAPPROVED_ROOT");
        }
        let files = files::snapshot(&self.project, &[&root], self.rules.as_deref())?;
        let prefix = format!("{root}/");
        let contents = files
            .into_iter()
            .map(|(name, data)| {
                let key = name.strip_prefix(&prefix).ok_or(Error::UnsafePath)?;
                Ok((key.to_owned(), data))
            })
            .collect::<Result<Files>>()?;
        Ok((root, contents))
    }

    fn save_destination(&self, path: &Path) -> Result<(PathBuf, bool)> {
        let dst = absolute_local(&self.project, path)?;
        if let Some(remote) = &self.remote {
            separate(&dst, &remote.target)?;
        }
        let parent = existing_parent(&dst)?;
        let resolved = parent
            .canonicalize()?
            .join(dst.strip_prefix(&parent).map_err(|_| Error::UnsafePath)?);
        if self.project.canonicalize()?.starts_with(&resolved) {
            return Err(Error::UnsafePath);
        }
        for dir in [&self.state, self.file.parent().ok_or(Error::UnsafePath)?] {
            separate(&dst, dir)?;
            separate(&resolved, &dir.canonicalize()?)?;
        }
        for root in &self.roots {
            let path = self.project.join(root);
            separate(&dst, &path)?;
            separate(&resolved, &path.canonicalize()?)?;
        }
        if dst == parent && fs::read_dir(&dst)?.next().is_some() {
            return fail("TARGET_NOT_EMPTY");
        }
        let inside = resolved.starts_with(self.project.canonicalize()?);
        Ok((dst, inside))
    }

    pub fn save_once(&self, source: &Path, destination: &Path, dry_run: bool) -> Result<Value> {
        selection::project_directory(&self.state)?;
        let _lock = if marker(&self.state, "client.lock")? {
            let lock = selection::open_single_file(&self.state.join("client.lock"))?;
            lock.try_lock().map_err(|_| Error::Sync("CLIENT_BUSY"))?;
            Some(lock)
        } else {
            None
        };
        check_cutover(&self.state)?;
        let (root, data) = self.saved_files(source)?;
        let (path, inside) = self.save_destination(destination)?;
        let mut report = json!({"source":root,"path":path,"files":data.len(),"dry_run":dry_run});
        if inside && marker(&self.project, ".git")? {
            report["warning"] =
                json!("Destination is inside a Git checkout. Review Git exclusions.");
        }
        if !dry_run {
            if self.require_uac {
                eprintln!("Save {root} to {}", path.display());
            }
            approval::authorize(self, "save local copy")?;
            if Self::load()? != *self || self.saved_files(source)?.1 != data {
                return fail("SOURCE_CHANGED");
            }
            make_dir(&path)?;
            self.save_destination(&path)?;
            if inside
                && !save(
                    &path.join(selection::SAVE_MARKER),
                    b"MergeSync local save\n",
                    false,
                )?
            {
                return fail("TARGET_NOT_EMPTY");
            }
            files::apply(&path, &Files::new(), &data)?;
        }
        Ok(report)
    }
}
