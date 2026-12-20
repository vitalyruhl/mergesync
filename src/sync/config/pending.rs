//! Capture to the ordinary local journal before a connector can prompt or fail.
//! Neither acquiring a connection nor returning it holds the client lock.
use super::*;
use crate::sync::{Files, Generation, Pending, encode, files, repository::Repository};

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
    fn connector_snapshot(&self, capture: bool) -> Result<Snapshot> {
        if self.connector.is_none() || self.require_uac || self.remote.is_none() {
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
                    let commit =
                        repo.capture(&live, &last.into_iter().collect::<Vec<_>>(), &self.id)?;
                    journal.pending.push(Pending {
                        commit,
                        events: vec![],
                        reviewed: None,
                    });
                    journal.record(&path)?;
                }
            }
        }
        Ok(Snapshot {
            scope,
            inventory: inventory(&live)?,
            journal: digest(&encode(&current)?),
        })
    }

    pub(super) fn prepare_connector_snapshot(&self, action: &str) -> Result<Snapshot> {
        self.connector_snapshot(matches!(action, "sync" | "push"))
    }

    pub(super) fn check_connector_snapshot(&self, expected: &Snapshot) -> Result<()> {
        if &self.connector_snapshot(false)? != expected {
            return fail("SOURCE_CHANGED");
        }
        Ok(())
    }
}
