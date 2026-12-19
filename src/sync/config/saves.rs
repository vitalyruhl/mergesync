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

fn in_checkout(parent: &Path) -> Result<bool> {
    for dir in parent.ancestors() {
        if marker(dir, ".git")? {
            return Ok(true);
        }
    }
    Ok(false)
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
        let files = files::snapshot(
            &self.project,
            &[&root],
            self.rules.as_deref(),
            self.includes_nested(),
        )?;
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
        Ok((dst, in_checkout(&parent)?))
    }

    fn save_guard(&self) -> Result<Option<fs::File>> {
        selection::project_directory(&self.state)?;
        let lock = if marker(&self.state, "client.lock")? {
            let lock = selection::open_single_file(&self.state.join("client.lock"))?;
            lock.try_lock().map_err(|_| Error::Sync("CLIENT_BUSY"))?;
            Some(lock)
        } else {
            None
        };
        check_cutover(&self.state)?;
        if Self::load()? != *self {
            return fail("PROFILE_CHANGED");
        }
        Ok(lock)
    }

    pub fn save_once(&self, source: &Path, destination: &Path, dry_run: bool) -> Result<Value> {
        let _lock = self.save_guard()?;
        let (root, data) = self.saved_files(source)?;
        let (path, inside) = self.save_destination(&dates::expand(destination)?)?;
        let mut report = json!({"source":root,"path":path,"files":data.len(),"dry_run":dry_run});
        if inside {
            report["warning"] =
                json!("Destination is inside a Git checkout. Review Git exclusions.");
        }
        if !dry_run {
            if self.require_uac {
                eprintln!("Save {root} to {}", path.display());
            }
            approval::authorize(self, "save local copy")?;
            self.write_copy(source, &path, &data)?;
        }
        Ok(report)
    }

    fn write_copy(&self, source: &Path, path: &Path, data: &Files) -> Result<()> {
        if Self::load()? != *self || &self.saved_files(source)?.1 != data {
            return fail("SOURCE_CHANGED");
        }
        self.save_destination(path)?;
        make_dir(path)?;
        let (_, inside) = self.save_destination(path)?;
        if (inside
            || path
                .canonicalize()?
                .starts_with(self.project.canonicalize()?))
            && !save(
                &path.join(selection::SAVE_MARKER),
                b"MergeSync local save\n",
                false,
            )?
        {
            return fail("TARGET_NOT_EMPTY");
        }
        files::apply(path, &Files::new(), data)
    }
}

mod dates;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveRule {
    id: String,
    source: String,
    destination: PathBuf,
    anchor: PathBuf,
    identity: (u64, u64),
}

impl Profile {
    fn save_rule(&self, id: &str) -> Result<&SaveRule> {
        self.saves
            .iter()
            .find(|r| r.id == id)
            .ok_or(Error::Sync("UNKNOWN_SAVE"))
    }

    pub fn list_saves(&self) -> Value {
        json!(self.saves)
    }

    pub fn remove_save(&mut self, id: &str) -> Result<()> {
        let _lock = self.lock_settings()?;
        self.save_rule(id)?;
        self.saves.retain(|r| r.id != id);
        self.persist(true)
    }

    pub fn register_save(
        &mut self,
        source: &Path,
        destination: &Path,
        dry_run: bool,
    ) -> Result<Value> {
        let (source, _) = self.saved_files(source)?;
        let mut destination = absolute_local(&self.project, destination)?;
        // A fixed recurring destination is the parent of the snapshots. A
        // collision must never redirect a copy beside the chosen directory.
        if dates::expand(&destination)? == destination {
            destination.push("{datetime}");
        }
        let first = dates::expand(&destination)?;
        let mut anchor = destination.parent().ok_or(Error::UnsafePath)?;
        while ["{date}", "{datetime}", "{year}"]
            .iter()
            .any(|key| anchor.to_string_lossy().contains(key))
        {
            anchor = anchor.parent().ok_or(Error::UnsafePath)?;
        }
        let id = digest(&crate::sync::encode(&(&source, &destination))?)[..16].to_owned();
        if self.saves.iter().any(|r| r.id == id) {
            return fail("SAVE_EXISTS");
        }
        let (preview, inside) = self.available_save(&first)?;
        let anchor = existing_parent(anchor)?;
        let rule = SaveRule {
            id,
            source,
            destination,
            identity: switch::archive_id(&anchor, false)?,
            anchor,
        };
        let mut report = json!({"id":rule.id,"source":rule.source,"destination":rule.destination,"path":preview,"dry_run":dry_run});
        if inside {
            report["warning"] =
                json!("Destination is inside a Git checkout. Review Git exclusions.");
        }
        if !dry_run {
            let _lock = self.lock_settings()?;
            if self.require_uac {
                eprintln!(
                    "Register local save {} to {}",
                    rule.source,
                    rule.destination.display()
                );
            }
            self.saves.push(rule);
            self.persist(true)?;
        }
        Ok(report)
    }

    fn available_save(&self, first: &Path) -> Result<(PathBuf, bool)> {
        let name = first
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or(Error::UnsafePath)?;
        for i in 0..10000 {
            let candidate = if i == 0 {
                first.to_owned()
            } else {
                first.with_file_name(format!("{name}-{i}"))
            };
            match self.save_destination(&candidate) {
                Err(Error::Sync("TARGET_NOT_EMPTY")) => continue,
                Ok(_) if candidate.try_exists()? => continue,
                other => return other,
            }
        }
        fail("SAVE_COLLISION")
    }

    pub fn run_save(&self, id: &str, dry_run: bool) -> Result<Value> {
        let _lock = self.save_guard()?;
        let rule = self.save_rule(id)?;
        let (_, data) = self.saved_files(Path::new(&rule.source))?;
        let (path, inside) = self.rule_destination(rule)?;
        let mut report =
            json!({"id":id,"path":path,"source":rule.source,"files":data.len(),"dry_run":dry_run});
        if inside {
            report["warning"] =
                json!("Destination is inside a Git checkout. Review Git exclusions.");
        }
        if !dry_run {
            if self.require_uac {
                eprintln!("Save {} to {}", rule.source, path.display());
            }
            approval::authorize(self, "run local save")?;
            self.record_copy(rule, &path, &data)?;
        }
        Ok(report)
    }
}
mod automatic;
pub use automatic::SaveOutcome;
