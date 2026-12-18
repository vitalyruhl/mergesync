//! Git plumbing only. Never check out a received tree, run its hooks or use its paths.
use super::{Files, INVALID, Result, fail};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub(super) struct Repository<'a>(pub &'a Path);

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

impl Repository<'_> {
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
        cmd.current_dir(self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.0.join("no-user-config"))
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
        let mut file = tempfile::NamedTempFile::new_in(self.0)?;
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
