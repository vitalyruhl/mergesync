//! Explicit Git push integration. Plain Git commands and hooks are never installed or changed.
use super::{Error, Result, fail};
use serde::{Deserialize, Serialize};
use std::{path::Path, process::Command};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Event {
    pub remote: String,
    pub reference: String,
    pub observed_before: Option<String>,
    pub after: String,
}

pub(super) struct Outcome {
    pub events: Vec<Event>,
    pub partial: bool,
    pub missed: bool,
}

fn git(path: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(path)
        .env("MERGESYNC_PUSH_ACTIVE", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("LC_ALL", "C");
    cmd
}

fn query(path: &Path, args: &[&str]) -> Result<String> {
    let out = git(path).args(args).output()?;
    if !out.status.success() {
        return fail("PRODUCT_GIT_ERROR");
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub(super) fn run(
    path: &Path,
    remote: &str,
    branches: &[&str],
    known: &[Event],
) -> Result<Outcome> {
    if std::env::var_os("MERGESYNC_PUSH_ACTIVE").is_some() {
        return fail("RECURSIVE_PUSH");
    }
    if branches.is_empty()
        || remote.is_empty()
        || !remote
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        || remote.starts_with(['-', '.'])
        || !query(path, &["remote"])?.lines().any(|r| r == remote)
    {
        return fail("INVALID_REMOTE");
    }
    let urls = query(path, &["remote", "get-url", "--all", "--push", remote])?;
    if urls.lines().count() != 1 || urls != query(path, &["remote", "get-url", remote])? {
        return fail("AMBIGUOUS_REMOTE");
    }
    let root = query(path, &["rev-parse", "--show-toplevel"])?;
    if std::fs::canonicalize(root)? != std::fs::canonicalize(path)? {
        return fail("WRONG_PRODUCT_ROOT");
    }
    let mut requested = Vec::new();
    let mut push = git(path);
    push.args(["push", "--porcelain", "--no-follow-tags", "--", remote]);
    for branch in branches {
        let reference = format!("refs/heads/{branch}");
        query(path, &["check-ref-format", &reference])?;
        let after = query(path, &["rev-parse", "--verify", &reference])?;
        let before = query(path, &["ls-remote", "--heads", remote, &reference])?;
        let observed_before = before.split_whitespace().next().map(str::to_owned);
        push.arg(format!("{after}:{reference}"));
        requested.push(Event {
            remote: remote.into(),
            reference,
            observed_before,
            after,
        });
    }
    let missed = requested.iter().any(|event| {
        event.observed_before.is_some()
            && !known.iter().any(|old| {
                old.remote == event.remote
                    && old.reference == event.reference
                    && Some(&old.after) == event.observed_before.as_ref()
            })
    });
    let output = push.output()?;
    let mut events = Vec::new();
    let mut unchanged = 0;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut fields = line.split('\t');
        let Some(flag) = fields.next() else { continue };
        let Some((_, dest)) = fields.next().and_then(|f| f.split_once(':')) else {
            continue;
        };
        let event = requested
            .iter()
            .find(|e| e.reference == dest)
            .ok_or(Error::Sync("UNKNOWN_PUSH_RESULT"))?;
        match flag {
            " " | "*" | "+" => events.push(event.clone()),
            "=" => unchanged += 1,
            _ => {}
        }
    }
    let partial = !output.status.success() || events.len() + unchanged != requested.len();
    if partial && events.is_empty() {
        return fail("PUSH_FAILED");
    }
    Ok(Outcome {
        events,
        partial,
        missed,
    })
}
