//! Inspect committed bytes without enrolling another client or applying to this one.
use super::*;
use crate::sync::{
    Changes, Files, HistoryEntry, Revision, files,
    repository::{Repository, Scratch},
};

#[derive(Serialize)]
pub struct RevisionDetail {
    #[serde(flatten)]
    pub entry: HistoryEntry,
    pub from: Option<usize>,
    pub files: usize,
    pub changes: Changes,
}

pub(in crate::sync) fn history_scratch(client: &Client) -> Result<Scratch> {
    let temp = selection::project_directory(&env::temp_dir())?;
    let parent = temp.canonicalize()?;
    for dir in [client.project, client.state, client.target] {
        if parent.starts_with(dir.canonicalize()?) {
            return Err(Error::UnsafePath);
        }
    }
    private_dir(&temp).map(Scratch)
}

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

    pub fn revision_detail(&self, revision: usize, from: Option<usize>) -> Result<RevisionDetail> {
        if revision == 0 || from == Some(0) {
            return fail("UNKNOWN_REVISION");
        }
        let base = from.or_else(|| (revision > 1).then_some(revision - 1));
        self.with_history(Some(revision), base, false, |entry, data, old, _| {
            Ok(RevisionDetail {
                entry,
                from: base,
                files: data.len(),
                changes: Changes::between(old, &data),
            })
        })
    }

    pub fn historical_text(&self, revision: usize, path: &str) -> Result<String> {
        self.with_history(Some(revision), None, true, |_, data, _, _| {
            // Exact archive key only. Never resolve a supplied name on the filesystem.
            let bytes = data.get(path).ok_or(Error::Sync("UNKNOWN_FILE"))?;
            if bytes.len() > 24 * 1024 {
                return fail("RESULT_TOO_LARGE");
            }
            if bytes.contains(&0) {
                return fail("NOT_TEXT");
            }
            String::from_utf8(bytes.clone()).map_err(|_| Error::Sync("NOT_TEXT"))
        })
    }

    fn validated_files(&self, repo: &Repository, item: &Revision) -> Result<Files> {
        let client = self.client(None)?;
        let data = repo.load(&item.commit, &self.id)?;
        files::validate_snapshot(
            repo.path,
            client.project,
            &client.roots,
            client.rules,
            client.nested_ignore,
            &data,
        )?;
        Ok(data)
    }

    fn with_history<T>(
        &self,
        revision: Option<usize>,
        base: Option<usize>,
        contents: bool,
        read: impl FnOnce(HistoryEntry, Files, Files, &Path) -> Result<T>,
    ) -> Result<T> {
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
        if contents {
            approval::authorize(self, "restore for inspection")?;
        }
        let scope = client.scope()?;
        let (generation, history) = client.checked_timeline()?;
        let n = revision.unwrap_or(history.len());
        if n == 0 || base == Some(0) {
            return fail("UNKNOWN_REVISION");
        }
        let history = history
            .get(..n.max(base.unwrap_or(0)))
            .ok_or(Error::Sync("UNKNOWN_REVISION"))?;
        let scratch = Scratch(private_dir(&temp)?);
        let repo = Repository::new(scratch.path());
        repo.init()?;
        let store = Store {
            encryption: client.encryption,
            signing: client.signing,
            path: client.target,
            id: &self.id,
        };
        store.download(&generation, &repo, history, 0)?;
        let tip = &history[n - 1];
        let entry = tip.entry(Some(&repo))?;
        let data = self.validated_files(&repo, tip)?;
        let old = base
            .map(|b| self.validated_files(&repo, &history[b - 1]))
            .transpose()?
            .unwrap_or_default();
        if Self::load()? != *self || client.scope()? != scope {
            return fail("PROFILE_CHANGED");
        }
        read(entry, data, old, &temp)
    }

    pub fn inspect_revision(
        &self,
        revision: Option<usize>,
        to: Option<&Path>,
    ) -> Result<Inspection> {
        let dst = to.map(|p| self.inspection_path(p)).transpose()?;
        self.with_history(revision, None, true, |entry, data, _, temp| {
            let path = match dst {
                None => {
                    let dir = private_dir(temp)?;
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
                revision: entry.revision,
                files: data.len(),
                commit: entry.commit,
            })
        })
    }
}
