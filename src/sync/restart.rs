//! Explicit decisions at a shared history boundary. No product Git operations.
use super::*;

impl Client<'_> {
    pub(super) fn restart(
        &self,
        action: Action<'_>,
        store: &Store<'_>,
        repo: &Repository<'_>,
        journal: &mut Journal,
        live: &Files,
        path: &Path,
    ) -> Result<Report> {
        let (mut generation, mut history) = store.timeline(&journal.scope)?;
        let result = match action {
            Action::Restart => {
                generation.require(&journal.generation, &history)?;
                journal.check(&history)?;
                if journal.applied != history.len()
                    || journal.recheck.is_some()
                    || journal.applying.is_some()
                    || !journal.pending.is_empty()
                    || journal.conflict.is_some()
                {
                    return fail("SYNC_BEFORE_RESET");
                }
                generation = store.restart(&journal.scope, &generation, &history)?;
                history.clear();
                journal.generation = generation;
                journal.finish(None, 0, receipt(&[])?);
                journal
                    .record(path)
                    .map_err(|_| Error::Sync("RESET_COMMITTED_CLIENT_PENDING"))?;
                "SHARED_REINITIALIZED"
            }
            Action::Adopt(decision, expected) => {
                if generation.lineage != journal.generation.lineage {
                    return fail("DIVERGED_HISTORY");
                }
                if generation.slot <= journal.generation.slot {
                    return fail("NO_NEW_GENERATION");
                }
                if generation.token(&history)? != expected {
                    return fail("TARGET_CHANGED");
                }
                store.download(&generation, repo, &history, 0)?;
                let tip = history.last().map(|r| r.commit.clone());
                let remote = match &tip {
                    Some(commit) => repo.load(commit, self.id)?,
                    None => Files::new(),
                };
                files::validate(
                    self.state,
                    self.project,
                    &self.roots,
                    self.rules,
                    self.nested_ignore,
                    &remote,
                )?;
                let desired = match decision {
                    Decision::Pull => remote.clone(),
                    Decision::Push => live.clone(),
                    // No common ancestor across generations. Keep independent
                    // paths and reject competing bytes at the same path.
                    Decision::Sync => files::merge(self.state, &Files::new(), live, &remote)?,
                };
                files::validate(
                    self.state,
                    self.project,
                    &self.roots,
                    self.rules,
                    self.nested_ignore,
                    &desired,
                )?;
                if files::snapshot(self.project, &self.roots, self.rules, self.nested_ignore)?
                    != *live
                {
                    return fail("SOURCE_CHANGED");
                }
                // Keep the old pending queue and the pre-apply bytes local.
                // Neither is replayed into the new generation.
                let backup = encode(journal)?;
                let archive = self
                    .state
                    .join(format!("prior-{}.json", &digest(&backup)[..24]));
                if !save(&archive, &backup, false)? && read(&archive)? != backup {
                    return fail("READBACK_FAILED");
                }
                let before = if desired != *live {
                    Some(repo.capture(live, &[], self.id)?)
                } else {
                    None
                };
                let current = store.history(&journal.scope, &generation)?;
                if generation.token(&current)? != expected {
                    return fail("TARGET_CHANGED");
                }
                if desired != remote {
                    let commit = repo.capture(
                        &desired,
                        &tip.as_deref().into_iter().collect::<Vec<_>>(),
                        self.id,
                    )?;
                    let mut item = Revision {
                        original: None,
                        proof: None,
                        schema: 2,
                        captured_at: None,
                        published_at: None,
                        mode: MODE.into(),
                        project: self.id.into(),
                        scope: journal.scope.clone(),
                        revision: history.len() + 1,
                        previous: tip,
                        source: commit.clone(),
                        commit,
                        bundle_sha256: String::new(),
                        events: Vec::new(),
                    };
                    if !store.publish(&generation, repo, &mut item, &current)? {
                        return fail("TARGET_CHANGED");
                    }
                    history.push(item);
                }
                let tip = history.last().map(|r| r.commit.clone());
                journal.generation = generation;
                journal.finish(None, 0, receipt(&[])?);
                if let Some(before) = before {
                    let commit = match tip {
                        Some(commit) => commit,
                        None => repo.capture(&Files::new(), &[], self.id)?,
                    };
                    journal.applying = Some(Apply {
                        before: Some(before),
                        commit,
                        revision: history.len(),
                        receipt: receipt(&history)?,
                    });
                    journal.record(path)?;
                    self.resume_apply(repo, journal, live, path)?;
                } else {
                    journal.finish(tip, history.len(), receipt(&history)?);
                    journal.record(path)?;
                }
                "VERIFIED"
            }
            _ => return Err(INVALID),
        };
        Ok(Report {
            schema_version: 1,
            version: env!("CARGO_PKG_VERSION"),
            mode: MODE,
            remote: result,
            revision: Some(history.len()),
            applied: journal.applied,
            pending: 0,
            conflict: None,
            local_changed: matches!(action, Action::Restart) && !live.is_empty(),
            product_push: None,
            missed_capture: false,
            saves: Vec::new(),
        })
    }
}
