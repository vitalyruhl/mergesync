//! Git plumbing only. Never check out a received tree, run its hooks or use its paths.
use super::{Files, INVALID, Result, fail};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use super::config::Identity;

// Git creates read-only loose and packed objects on Windows. TempDir drop
// otherwise leaves private snapshot data behind, including on early errors.
pub(super) struct Scratch(pub tempfile::TempDir);

impl Scratch {
    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

#[cfg(windows)]
impl Drop for Scratch {
    fn drop(&mut self) {
        use crate::selection::{clear_scratch_readonly, project_directory};
        let objects = self.path().join("objects");
        if project_directory(&objects).is_err() {
            return;
        }
        let Ok(dirs) = std::fs::read_dir(objects) else {
            return;
        };
        let hex = |name: &std::ffi::OsStr, len| {
            name.len() == len && name.as_encoded_bytes().iter().all(u8::is_ascii_hexdigit)
        };
        for dir in dirs.flatten() {
            let packed = dir.file_name() == "pack";
            if (!packed && !hex(&dir.file_name(), 2)) || project_directory(&dir.path()).is_err() {
                continue;
            }
            let Ok(files) = std::fs::read_dir(dir.path()) else {
                continue;
            };
            for entry in files.flatten() {
                let path = entry.path();
                let object = if packed {
                    matches!(
                        path.extension().and_then(|s| s.to_str()),
                        Some("idx" | "pack" | "rev")
                    )
                } else {
                    hex(&entry.file_name(), 38)
                };
                if object {
                    let _ = clear_scratch_readonly(&path);
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn scratch_cleanup_preserves_attributes_of_linked_files() {
    use std::fs;
    let root = tempfile::tempdir().unwrap();
    let other = root.path().join("unrelated");
    fs::write(&other, "unchanged").unwrap();
    let scratch = Scratch(tempfile::tempdir_in(root.path()).unwrap());
    let dir = scratch.path().join("objects/ab");
    fs::create_dir_all(&dir).unwrap();
    fs::hard_link(&other, dir.join("1".repeat(38))).unwrap();
    let writable = fs::metadata(&other).unwrap().permissions();
    let mut readonly = writable.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&other, readonly).unwrap();
    drop(scratch);
    let preserved = fs::metadata(&other).unwrap().permissions().readonly();
    fs::set_permissions(&other, writable).unwrap();
    assert!(preserved);
    assert_eq!(fs::read(other).unwrap(), b"unchanged");
}

pub(super) struct Repository<'a> {
    pub path: &'a Path,
    pub author: Option<Identity>,
}

fn oid(bytes: &[u8]) -> Result<String> {
    let value = std::str::from_utf8(bytes).map_err(|_| INVALID)?.trim();
    if !valid_oid(value) {
        return Err(INVALID);
    }
    Ok(value.into())
}

pub(super) fn valid_oid(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

impl<'a> Repository<'a> {
    pub fn new(path: &'a Path) -> Self {
        Self { path, author: None }
    }
    fn command(&self) -> Command {
        let mut cmd = Command::new("git");
        for (name, _) in std::env::vars_os() {
            if name
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(name);
            }
        }
        cmd.current_dir(self.path)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.path.join("no-user-config"))
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args([
                "--git-dir=.",
                "-c",
                "core.longpaths=true",
                "-c",
                "core.hooksPath=disabled-hooks",
                "-c",
                "gc.auto=0",
                "-c",
                "user.name=MergeSync",
                "-c",
                "user.email=mergesync@localhost",
                "-c",
                "commit.gpgSign=false",
            ]);
        if let Some(author) = &self.author {
            cmd.env("GIT_AUTHOR_NAME", &author.name)
                .env("GIT_AUTHOR_EMAIL", &author.email)
                .env("GIT_COMMITTER_NAME", &author.name)
                .env("GIT_COMMITTER_EMAIL", &author.email);
        }
        cmd
    }

    fn git(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
        let mut child = self
            .command()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let sent = child.stdin.take().unwrap().write_all(input);
        let output = child.wait_with_output()?;
        if !output.status.success() {
            return fail("STATE_GIT_ERROR");
        }
        sent?;
        Ok(output.stdout)
    }

    pub fn init(&self) -> Result<()> {
        self.git(
            &[
                "init",
                "--bare",
                "--template=",
                "--object-format=sha1",
                "-q",
            ],
            &[],
        )?;
        Ok(())
    }

    // One binary-safe blob per snapshot. Only the small JSON header contains names.
    // Git packs unchanged regions as deltas without applying line-ending filters.
    pub fn capture(&self, files: &Files, parents: &[&str], project: &str) -> Result<String> {
        let lengths: Vec<_> = files
            .iter()
            .map(|(name, data)| (name, data.len()))
            .collect();
        let mut data = serde_json::to_vec(&(1, project, lengths)).map_err(|_| INVALID)?;
        data.push(b'\n');
        for bytes in files.values() {
            data.extend_from_slice(bytes);
        }
        let blob = oid(&self.git(&["hash-object", "-w", "--stdin"], &data)?)?;
        let entry = format!("100644 blob {blob}\tsnapshot\n");
        let tree = oid(&self.git(&["mktree"], entry.as_bytes())?)?;
        let mut args = vec!["commit-tree", &tree, "-m", "MergeSync snapshot"];
        let trailer;
        if let Some(author) = &self.author {
            author.validate()?;
            trailer = format!(
                "MergeSync-Labels-v1: {}",
                serde_json::to_string(&(&author.device, &author.agent)).map_err(|_| INVALID)?
            );
            args.extend(["-m", &trailer]);
        }
        for parent in parents {
            if !valid_oid(parent) {
                return Err(INVALID);
            }
            args.extend(["-p", *parent]);
        }
        let commit = oid(&self.git(&args, &[])?)?;
        self.pin(&commit)?;
        Ok(commit)
    }

    // Names are display metadata supplied by the author. Old commits have
    // no label trailer and retain the original anonymous representation.
    pub fn attribution(&self, source: &str) -> Result<Option<Identity>> {
        if !valid_oid(source) {
            return Err(INVALID);
        }
        let raw = self.git(&["show", "-s", "--format=%an%x00%ae%x00%B", source], &[])?;
        let Ok(line) = std::str::from_utf8(&raw) else {
            return Ok(None);
        };
        let mut fields = line.splitn(3, '\0');
        let (Some(name), Some(email), Some(body)) = (fields.next(), fields.next(), fields.next())
        else {
            return Ok(None);
        };
        let Some(raw) = body
            .trim_end()
            .strip_prefix("MergeSync snapshot\n\nMergeSync-Labels-v1: ")
        else {
            return Ok(None);
        };
        let Ok((device, agent)) = serde_json::from_str::<(Option<String>, Option<String>)>(raw)
        else {
            return Ok(None);
        };
        let author = Identity {
            name: name.into(),
            email: email.into(),
            device,
            agent,
        };
        Ok(author.validate().ok().map(|_| author))
    }

    // The source is the offline snapshot, even when publication produced a merge commit.
    pub fn capture_time(&self, source: &str) -> Result<chrono::DateTime<chrono::Utc>> {
        if !valid_oid(source) {
            return Err(INVALID);
        }
        let output = self.git(&["show", "-s", "--format=%ct", source], &[])?;
        let seconds = std::str::from_utf8(&output)
            .map_err(|_| INVALID)?
            .trim()
            .parse()
            .map_err(|_| INVALID)?;
        chrono::DateTime::from_timestamp(seconds, 0).ok_or(INVALID)
    }

    pub fn load(&self, commit: &str, id: &str) -> Result<Files> {
        if !valid_oid(commit) {
            return Err(INVALID);
        }
        let data = self.git(&["cat-file", "blob", &format!("{commit}:snapshot")], &[])?;
        let split = data.iter().position(|b| *b == b'\n').ok_or(INVALID)?;
        let (version, project, names): (u32, String, Vec<(String, usize)>) =
            serde_json::from_slice(&data[..split]).map_err(|_| INVALID)?;
        if version != 1 || project != id {
            return Err(INVALID);
        }
        let mut tail = &data[split + 1..];
        let mut files = Files::new();
        for (name, len) in names {
            let (bytes, rest) = tail.split_at_checked(len).ok_or(INVALID)?;
            if files.insert(name, bytes.to_owned()).is_some() {
                return Err(INVALID);
            }
            tail = rest;
        }
        if !tail.is_empty() {
            return Err(INVALID);
        }
        Ok(files)
    }

    fn pin(&self, commit: &str) -> Result<()> {
        self.git(
            &[
                "update-ref",
                &format!("refs/mergesync/snapshots/{commit}"),
                commit,
            ],
            &[],
        )?;
        Ok(())
    }

    pub fn bundle(&self, commit: &str, previous: Option<&str>) -> Result<Vec<u8>> {
        let reference = format!("refs/mergesync/snapshots/{commit}");
        let mut args = vec!["bundle", "create", "-", &reference];
        let exclude;
        if let Some(parent) = previous {
            exclude = format!("^{parent}");
            args.push(&exclude);
        }
        // All positional arguments are revisions. Avoid probing the long
        // snapshot ref as a filesystem path relative to the bare repository.
        args.push("--");
        self.git(&args, &[])
    }

    pub fn import(
        &self,
        bytes: &[u8],
        commit: &str,
        previous: Option<&str>,
        source: &str,
    ) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(self.path)?;
        file.write_all(bytes)?;
        let path = file.path().to_str().ok_or(INVALID)?;
        self.git(&["bundle", "verify", path], &[])?;
        let refs = self.git(&["bundle", "unbundle", path], &[])?;
        let expected = format!("{commit} refs/mergesync/snapshots/{commit}");
        if std::str::from_utf8(&refs).map_err(|_| INVALID)?.trim() != expected {
            return Err(INVALID);
        }
        let line = self.git(&["rev-list", "--parents", "-1", commit], &[])?;
        let mut expected = vec![commit];
        if let Some(parent) = previous {
            expected.push(parent);
        }
        if source != commit {
            expected.push(source);
        }
        if std::str::from_utf8(&line)
            .map_err(|_| INVALID)?
            .split_whitespace()
            .ne(expected)
        {
            return Err(INVALID);
        }
        self.pin(commit)
    }
}
