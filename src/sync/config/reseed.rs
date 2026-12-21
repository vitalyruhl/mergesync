//! Offline recovery. Never resolve or open the saved remote path.
//! Prepare a complete local state first. The profile replacement activates it.
use super::migrate::{copy_objects, require_token, retain, token_of, verify_destination};
use super::*;
use crate::sync::{
    Files, Generation, INVALID, MODE, Revision, encode, files, receipt, repository::Repository,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn baseline(item: &Revision, generation: Generation) -> Result<Journal> {
    Ok(Journal {
        unsigned_origin: None,
        generation,
        project: item.project.clone(),
        scope: item.scope.clone(),
        applied: 1,
        recheck: None,
        base: Some(item.commit.clone()),
        pending: vec![],
        known: vec![],
        receipt: receipt(std::slice::from_ref(item))?,
        conflict: None,
        applying: None,
    })
}

impl Profile {
    fn recovery_review(&self, name: &str, dst: &Path) -> Result<(Value, Files)> {
        let client = self.client(Some(name))?;
        self.with_target(name, dst)?;
        separate(client.target, dst)?;
        let destination_id = switch::archive_id(dst, true)?;
        let resolved = dst.canonicalize()?;
        for dir in [
            &self.project,
            &self.state,
            self.file.parent().ok_or(Error::UnsafePath)?,
        ] {
            separate(&dir.canonicalize()?, &resolved)?;
        }
        let journal = client
            .local_journal()?
            .ok_or(Error::Sync("ESTABLISHED_CLIENT_REQUIRED"))?;
        if journal.applying.is_some() || journal.conflict.is_some() || journal.recheck.is_some() {
            return fail("PENDING_WORK");
        }
        if journal.applied == 0 || journal.base.is_none() {
            return fail("ESTABLISHED_CLIENT_REQUIRED");
        }
        let live = files::snapshot(
            client.project,
            &client.roots,
            client.rules,
            client.nested_ignore,
        )?;
        if live.is_empty()
            || client
                .roots
                .iter()
                .any(|root| !live.keys().any(|p| p.starts_with(&format!("{root}/"))))
        {
            return fail("INCOMPLETE_SELECTION");
        }
        let hashes: BTreeMap<_, _> = live.iter().map(|(p, b)| (p, digest(b))).collect();
        let report = json!({"operation":"remote reseed","source":client.target,"destination":dst,
            "project":self.id,"scope":journal.scope,"generation":journal.generation,
            "applied":journal.applied,"revision":1,"pending":journal.pending.len(),
            "changes":client.diff()?,"count":live.len(),"files":hashes,"digest":digest(&encode(&hashes)?),
            "warning":"Unsigned plaintext. Verify all roots against peers and backups. Remote-only history will be lost. Pending records will not be replayed. Peers need fresh state."});
        Ok((
            json!({"original":self,"journal":journal,"destination_id":destination_id,"report":report}),
            live,
        ))
    }

    fn prepare_seed(
        &self,
        next: &Profile,
        review: &Value,
        live: &Files,
        lineage: &str,
    ) -> Result<()> {
        // Keep the exact bundle and manifest across retries, even if a later
        // Git commit of the same files would have a different timestamp.
        let temp = tempfile::tempdir_in(&self.state)?;
        let path = temp.path();
        let dir = path.join("history.git");
        let mut repo = Repository::new(&dir);
        repo.author = self.author.clone();
        fs::create_dir(repo.path)?;
        repo.init()?;
        let commit = repo.capture(live, &[], &self.id)?;
        let archive = path.join("seed");
        fs::create_dir(&archive)?;
        let store = Store {
            encryption: None,
            signing: None,
            path: &archive,
            id: &self.id,
        };
        let generation = Generation {
            lineage: Some(lineage.into()),
            ..Generation::default()
        };
        store.initialize(generation.lineage.clone())?;
        let mut item = Revision {
            original: None,
            proof: None,
            schema: 2,
            captured_at: None,
            published_at: None,
            project: self.id.clone(),
            scope: review["report"]["scope"].as_str().ok_or(INVALID)?.into(),
            mode: MODE.into(),
            revision: 1,
            previous: None,
            source: commit.clone(),
            commit,
            bundle_sha256: String::new(),
            events: vec![],
        };
        if !store.publish(&generation, &repo, &mut item, &[])? {
            return Err(INVALID);
        }
        baseline(&item, generation)?.record(&path.join("journal.json"))?;
        retain(&path.join("reseed.json"), &encode(review)?)?;
        fs::File::create_new(path.join("client.lock"))?;
        fs::rename(path, &next.state)?;
        Ok(())
    }

    pub fn reseed_remote(&self, name: &str, path: &Path, expect: Option<&str>) -> Result<Value> {
        self.require_unsigned()?;
        let _lock = self.cutover_lock()?;
        let dst = target_path(path, &self.id)?;
        let active = self.client(Some(name))?.target == dst;
        if let Some(t) = expect {
            require_token(t)?;
        }
        let mut original = self.clone();
        if active {
            check_cutover(&self.state)?;
            let bytes = read(&self.state.join("reseed.json"))?;
            if expect != Some(digest(&bytes).as_str()) {
                return fail("TARGET_CHANGED");
            }
            let saved: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            original = serde_json::from_value(saved["original"].clone()).map_err(|_| INVALID)?;
            original.file = self.file.clone();
            original.policy_hash = self.policy_hash.clone();
        }
        let pending = original.state.join("reseed.pending");
        let retry = marker(&original.state, "reseed.pending")?;
        if retry {
            if expect.map(str::as_bytes) != Some(read(&pending)?.as_slice()) {
                return fail("RESEED_PENDING");
            }
        } else {
            check_cutover(&original.state)?;
            if active {
                return fail("TARGET_CHANGED");
            }
        }
        let (review, live) = original.recovery_review(name, &dst)?;
        let token = token_of(&review)?;
        if expect.is_some_and(|t| t != token) {
            return fail("TARGET_CHANGED");
        }
        if !retry && fs::read_dir(&dst)?.next().is_some() {
            return fail("TARGET_NOT_EMPTY");
        }
        let mut next = original.with_target(name, &dst)?;
        let state_name = format!("seed-{}", &token[..16]);
        next.state = original.state.join(&state_name);
        if active {
            // Check the binding before using the recovered state path. The
            // checkpoint itself must match the validated seed below.
            let mut bound = self.clone();
            bound.unsigned_origin.clone_from(&original.unsigned_origin);
            if next != bound {
                return fail("PROFILE_CHANGED");
            }
        }
        let lineage = digest(token.as_bytes());
        let mut report = review["report"].clone();
        report["expect"] = json!(token);
        report["lineage"] = json!(lineage);
        report["activated"] = json!(false);
        if expect.is_none() {
            return Ok(report);
        }
        approval::authorize(&next, "remote reseed")?;
        if !marker(&original.state, &state_name)? {
            if retry {
                return fail("TARGET_CHANGED");
            }
            original.prepare_seed(&next, &review, &live, &lineage)?;
        }
        selection::project_directory(&next.state)?;
        let _prepared_lock = if active {
            None
        } else {
            let lock = selection::open_single_file(&next.state.join("client.lock"))?;
            lock.try_lock().map_err(|_| Error::Sync("CLIENT_BUSY"))?;
            Some(lock)
        };
        if read(&next.state.join("reseed.json"))? != encode(&review)? {
            return fail("TARGET_CHANGED");
        }
        let seed = next.state.join("seed");
        let scope = review["report"]["scope"].as_str().ok_or(INVALID)?;
        let archive = Store {
            encryption: None,
            signing: None,
            path: &seed,
            id: &self.id,
        }
        .inventory(scope)?;
        let [(generation, history)] = archive.generations.as_slice() else {
            return Err(INVALID);
        };
        let [item] = history.as_slice() else {
            return Err(INVALID);
        };
        let initial = baseline(item, generation.clone())?;
        if generation.slot != 0
            || generation.lineage.as_ref() != Some(&lineage)
            || read(&next.state.join("journal.json"))? != encode(&initial)?
            || Repository::new(&next.state.join("history.git")).load(&item.commit, &self.id)?
                != live
        {
            return fail("TARGET_CHANGED");
        }
        // The retired profile retains its imported prefix in the review.
        // Anchor its successor to the verified first revision of this lineage.
        if original.unsigned_origin.is_some() {
            next.unsigned_origin = Some((initial.applied, initial.receipt));
        }
        if active && next.unsigned_origin != self.unsigned_origin {
            return fail("PROFILE_CHANGED");
        }
        if !active {
            self.verify_restore(&seed, &archive, &live)?;
            if original.recovery_review(name, &dst)?.0 != review {
                return fail("SOURCE_CHANGED");
            }
            if !retry {
                if fs::read_dir(&dst)?.next().is_some() {
                    return fail("TARGET_NOT_EMPTY");
                }
                retain(
                    &original.state.join(format!("reseed-{token}.json")),
                    &encode(&review)?,
                )?;
                // This fence stays in the retired state. It cannot be reused
                // for transfers if someone restores only the old profile.
                retain(&pending, token.as_bytes())?;
            }
            copy_objects(&seed, &dst, &archive.objects)?;
        }
        let copied = Store {
            encryption: None,
            signing: None,
            path: &dst,
            id: &self.id,
        }
        .inventory(scope)?;
        if copied.objects != archive.objects {
            return fail("TARGET_CHANGED");
        }
        self.verify_restore(&dst, &copied, &live)?;
        verify_destination(&dst, &archive.objects, true)?;
        if Self::load()? != *self
            || read(&pending)? != token.as_bytes()
            || original.recovery_review(name, &dst)?.0 != review
        {
            return fail("SOURCE_CHANGED");
        }
        if !active {
            next.persist(true)?;
        }
        report["activated"] = json!(true);
        Ok(report)
    }
}
