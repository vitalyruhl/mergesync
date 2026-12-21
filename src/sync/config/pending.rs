//! Capture to the ordinary local journal before a connector can prompt or fail.
//! Neither acquiring a connection nor returning it holds the client lock.
use super::*;
use crate::sync::{
    Files, Generation, Pending, encode, files,
    repository::{Repository, Scratch},
};

#[derive(PartialEq)]
pub(super) struct Snapshot {
    scope: String,
    inventory: String,
    journal: String,
}

fn inventory(live: &Files) -> Result<String> {
    let files: Vec<_> = live
        .iter()
        .map(|(name, data)| (name, digest(data)))
        .collect();
    Ok(digest(&encode(&files)?))
}

fn check_bundle(client: &Client<'_>, bundle: &[u8]) -> Result<()> {
    // age adds framing and recipient data. A Git bundle already over the
    // limit cannot fit. Otherwise measure the actual encrypted object.
    connector::check_size(bundle)?;
    let encryption = client.encryption.ok_or(super::super::INVALID)?;
    connector::check_size(&encryption.seal(bundle)?)
}

// Keep rejected snapshots out of the private history as well as the queue.
// The sibling scratch repository can read the existing parent objects, but
// writes only into its own object database. Use a fixed relative alternate.
fn staged_bundle(
    client: &Client<'_>,
    repo: &Repository,
    live: &Files,
    parents: &[&str],
) -> Result<(String, Vec<u8>)> {
    let scratch = Scratch(tempfile::tempdir_in(client.state)?);
    let mut stage = Repository::new(scratch.path());
    stage.author = repo.author.clone();
    stage.init()?;
    if !parents.is_empty() {
        fs::write(
            stage.path.join("objects/info/alternates"),
            b"../../history.git/objects\n",
        )?;
    }
    let commit = stage.capture(live, parents, client.id)?;
    let bundle = stage.bundle(&commit, parents.first().copied())?;
    check_bundle(client, &bundle)?;
    Ok((commit, bundle))
}

pub(super) fn check_merge(
    client: &Client<'_>,
    repo: &Repository,
    live: &Files,
    commit: &str,
    tip: &str,
) -> Result<()> {
    staged_bundle(client, repo, live, &[tip, commit]).map(drop)
}

impl Snapshot {
    // The executing client already holds client.lock. Its journal advances as
    // part of normal transfer, but the reviewed source and scope must not.
    pub(super) fn check_source(&self, profile: &Profile) -> Result<()> {
        let client = profile.client_for(&profile.state);
        let live = files::snapshot(
            client.project,
            &client.roots,
            client.rules,
            client.nested_ignore,
        )?;
        if inventory(&live)? != self.inventory {
            return fail("SOURCE_CHANGED");
        }
        self.check_scope(profile)
    }

    pub(super) fn check_scope(&self, profile: &Profile) -> Result<()> {
        profile.check_encryption_setup()?;
        if profile.client_for(&profile.state).scope()? != self.scope {
            return fail("SOURCE_CHANGED");
        }
        Ok(())
    }
}

impl Profile {
    fn connector_snapshot(&self, capture: bool) -> Result<(Snapshot, bool)> {
        let connector = self
            .connector
            .as_ref()
            .ok_or(Error::Sync("CONNECTOR_REQUIRED"))?;
        if self.require_uac || self.remote.is_none() {
            return fail("CONNECTOR_REQUIRED");
        }
        let _lock = self.lock_settings()?;
        self.check_encryption_setup()?;
        // Never consult the storage path here, even to determine availability.
        let client = self.client_for(&self.state);
        let scope = client.scope()?;
        let live = files::snapshot(
            client.project,
            &client.roots,
            client.rules,
            client.nested_ignore,
        )?;
        let mut current = client.local_journal()?;
        let mut first_capture = false;
        if capture {
            let path = self.state.join("journal.json");
            let repo_dir = self.state.join("history.git");
            let mut repo = Repository::new(&repo_dir);
            repo.author = self.author.clone();
            if current.is_none() {
                for entry in fs::read_dir(&self.state)? {
                    let name = entry?.file_name();
                    if name != "client.lock" && !(self.signing.is_some() && name == "signing") {
                        return fail("STATE_NOT_EMPTY");
                    }
                }
                let empty = Journal::empty(&self.id, scope.clone(), Generation::default())?;
                fs::create_dir(&repo_dir)?;
                repo.init()?;
                empty.record(&path)?;
                current = Some(empty);
            }
            let journal = current.as_mut().ok_or(super::super::INVALID)?;
            if journal.conflict.is_some() {
                return fail("CONFLICT");
            }
            if journal.recheck.is_some() {
                return fail("RECHECK_REQUIRED");
            }
            if journal.applying.is_none() {
                if let Some(policy) = &self.signing {
                    policy.check_local_access(&repo, &self.id, journal.base.as_deref(), &live)?;
                }
                let last = journal.last();
                let changed = match last {
                    Some(commit) => repo.load(commit, &self.id)? != live,
                    None => !live.is_empty(),
                };
                if changed {
                    let parents = last.into_iter().collect::<Vec<_>>();
                    let commit = if connector.has_transfer() {
                        // Older clients could queue an oversized bundle. Never
                        // discard that work or keep appending behind it.
                        let mut previous = journal.base.as_deref();
                        for item in &journal.pending {
                            check_bundle(&client, &repo.bundle(&item.commit, previous)?)?;
                            previous = Some(&item.commit);
                        }
                        let (commit, bundle) = staged_bundle(&client, &repo, &live, &parents)?;
                        repo.import(&bundle, &commit, last, &commit)?;
                        commit
                    } else {
                        repo.capture(&live, &parents, &self.id)?
                    };
                    first_capture = journal.pending.is_empty();
                    journal.pending.push(Pending {
                        commit,
                        events: vec![],
                        reviewed: None,
                    });
                    journal.record(&path)?;
                }
            }
        }
        let snapshot = Snapshot {
            scope,
            inventory: inventory(&live)?,
            journal: digest(&encode(&current)?),
        };
        Ok((snapshot, first_capture))
    }

    pub(super) fn prepare_connector_snapshot(&self, action: &str) -> Result<(Snapshot, bool)> {
        self.connector_snapshot(matches!(action, "sync" | "push"))
    }

    pub(super) fn check_connector_snapshot(&self, expected: &Snapshot) -> Result<()> {
        if &self.connector_snapshot(false)?.0 != expected {
            return fail("SOURCE_CHANGED");
        }
        Ok(())
    }

    // Called before any publication and only for this invocation's first
    // capture into an empty queue. Keep the pinned private Git copy. If any
    // input changed while waiting for the provider, keep the queue too.
    pub(super) fn reject_first_capture(&self, snapshot: &Snapshot) -> Result<()> {
        let _lock = self.lock_settings()?;
        let client = self.client_for(&self.state);
        let mut journal = client.local_journal()?.ok_or(super::super::INVALID)?;
        if journal.pending.len() != 1 || digest(&encode(&journal)?) != snapshot.journal {
            return fail("SOURCE_CHANGED");
        }
        snapshot.check_source(self)?;
        journal.pending.pop();
        journal.record(&self.state.join("journal.json"))
    }
}
