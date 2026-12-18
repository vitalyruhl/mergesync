//! Inspect committed bytes without enrolling another client or applying to this one.
use super::*;
use crate::sync::{Files, files, repository::Repository};

#[derive(Serialize)]
pub struct Inspection {
    pub path: PathBuf,
    pub revision: usize,
    pub files: usize,
    pub commit: String,
}

fn private_dir(parent: &Path) -> Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("mergesync-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    Ok(builder.tempdir_in(parent)?)
}

fn empty(path: &Path) -> Result<()> {
    selection::project_directory(path)?;
    if fs::read_dir(path)?.next().is_some() {
        return fail("TARGET_NOT_EMPTY");
    }
    Ok(())
}

impl Profile {
    fn inspection_exclusions(&self) -> Result<[&Path; 4]> {
        Ok([
            &self.project,
            &self.state,
            self.client(None)?.target,
            self.file.parent().ok_or(Error::UnsafePath)?,
        ])
    }

    // Resolve the existing parent as well as the final component. Checking
    // both spellings catches Windows short aliases and symlinked ancestors.
    fn inspection_path(&self, path: &Path) -> Result<PathBuf> {
        let dst = target_path(path, &self.id)?;
        let name = dst
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(Error::UnsafePath)?;
        selection::validate_name(name)?;
        let parent = selection::project_directory(dst.parent().ok_or(Error::UnsafePath)?)?;
        let exists = marker(&parent, name)?;
        let resolved = if exists {
            selection::project_directory(&dst)?;
            dst.canonicalize()?
        } else {
            parent.canonicalize()?.join(name)
        };
        for dir in self.inspection_exclusions()? {
            separate(dir, &dst)?;
            separate(&dir.canonicalize()?, &resolved)?;
        }
        if exists {
            empty(&dst)?;
        }
        Ok(dst)
    }

    pub fn inspect_revision(
        &self,
        revision: Option<usize>,
        to: Option<&Path>,
    ) -> Result<Inspection> {
        let client = self.client(None)?;
        selection::project_directory(&self.state)?;
        let _lock = if marker(&self.state, "client.lock")? {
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
        let temp = selection::project_directory(&env::temp_dir())?;
        // Never create scratch data inside the checkout, client state or archive.
        let parent = temp.canonicalize()?;
        for dir in self.inspection_exclusions()? {
            if parent.starts_with(dir.canonicalize()?) {
                return Err(Error::UnsafePath);
            }
        }
        let dst = to.map(|p| self.inspection_path(p)).transpose()?;
        approval::authorize(self, "restore for inspection")?;
        let scope = client.scope()?;
        let (generation, history) = client.checked_timeline()?;
        let n = revision.unwrap_or(history.len());
        let history = history
            .get(..n)
            .filter(|items| !items.is_empty())
            .ok_or(Error::Sync("UNKNOWN_REVISION"))?;
        let tip = history.last().ok_or(Error::Sync("UNKNOWN_REVISION"))?;
        let scratch = private_dir(&temp)?;
        let repo = Repository(scratch.path());
        repo.init()?;
        let store = Store {
            path: client.target,
            id: &self.id,
        };
        store.download(&generation, &repo, history, 0)?;
        let data = repo.load(&tip.commit, &self.id)?;
        files::validate_snapshot(
            scratch.path(),
            client.project,
            &client.roots,
            client.rules,
            &data,
        )?;
        if Self::load()? != *self || client.scope()? != scope {
            return fail("PROFILE_CHANGED");
        }
        let path = match dst {
            None => {
                let dir = private_dir(&temp)?;
                files::apply(dir.path(), &Files::new(), &data)?;
                dir.keep()
            }
            Some(path) => {
                let path = self.inspection_path(&path)?;
                if !path.try_exists()? {
                    fs::create_dir(&path)?;
                }
                empty(&path)?;
                files::apply(&path, &Files::new(), &data)?;
                path
            }
        };
        Ok(Inspection {
            path,
            revision: n,
            files: data.len(),
            commit: tip.commit.clone(),
        })
    }
}
