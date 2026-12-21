//! An approved protection change creates a separate, independently recoverable
//! archive. The old profile, history and working files stay in place.
use super::migrate::{copy_objects, retain, token_of, verify_destination};
use super::*;
use crate::sync::{
    Generation, INVALID, Revision, encode, files, receipt,
    repository::{Repository, Scratch},
    store::MARKER,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const CHANGED: Error = Error::Sync("TARGET_CHANGED");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prepared {
    token: String,
    signing: Option<Policy>,
    objects: BTreeMap<String, String>,
    head: String,
}

fn store<'a>(p: &'a Profile, path: &'a Path) -> Store<'a> {
    Store {
        encryption: p.encryption.as_ref(),
        signing: p.signing.as_ref(),
        path,
        id: &p.id,
    }
}

fn archive_objects(dir: &Path, history: &[Revision]) -> Result<BTreeMap<String, String>> {
    let mut objects = BTreeMap::new();
    objects.insert(MARKER.to_owned(), digest(&read(&dir.join(MARKER))?));
    for r in history {
        let name = format!("{:016}.json", r.revision);
        objects.insert(name.clone(), digest(&read(&dir.join(name))?));
        objects.insert(
            format!("{}.bundle", r.bundle_sha256),
            r.bundle_sha256.clone(),
        );
    }
    verify_destination(dir, &objects, true)?;
    Ok(objects)
}

impl Profile {
    fn transition_source(&self) -> Result<Vec<Revision>> {
        let journal = self.clean_journal()?;
        let source = self.client(None)?;
        let (generation, history) = source.checked_timeline()?;
        if generation != Generation::default() {
            return fail("MULTI_GENERATION_TRANSITION_UNSUPPORTED");
        }
        if history.len() != journal.applied {
            return fail("SYNC_BEFORE_MIGRATION");
        }
        store(self, source.target).verify(&generation, &history)?;
        Ok(history)
    }

    fn plain_scope(&self) -> Result<String> {
        let mut client = self.client_for(&self.state);
        client.encryption = None;
        client.scope()
    }

    fn plan_transition(&self, source: &Self, dst: &Path, history: &[Revision]) -> Result<Value> {
        let remote = source.remote.as_ref().ok_or(INVALID)?;
        let (old_id, new_id) = source.archive_pair(&remote.name, dst)?;
        if self.id != source.id || self.plain_scope()? != source.plain_scope()? {
            return fail("SCOPE_CHANGED");
        }
        if !self.selected_status()?.files.is_empty() {
            return fail("RESTORE_REQUIRES_EMPTY_CLIENT");
        }
        let before = source
            .encryption
            .as_ref()
            .map(Encryption::recipient_ids)
            .unwrap_or_default();
        let after = self
            .encryption
            .as_ref()
            .map(Encryption::recipient_ids)
            .unwrap_or_default();
        let scope = self.client_for(dst).scope()?;
        // A protection-only transition cannot change selection or remove
        // working files. Count the pinned tip, independent of later edits.
        let tip = history.last().ok_or(INVALID)?;
        let retained = Repository::new(&source.state.join("history.git"))
            .load(&tip.commit, &source.id)?
            .len();
        let mut report = json!({
            "operation":"encryption migrate","source":remote.target,"destination":dst,
            "project":self.id,"source_head":receipt(history)?,"revision":history.len(),
            "source_archive":source.signing.as_ref().map(|p|&p.archive),
            "source_fingerprint":source.encryption.as_ref().map(Encryption::fingerprint).transpose()?,
            "destination_fingerprint":self.encryption.as_ref().map(Encryption::fingerprint).transpose()?,
            "unsigned_source_revisions":history.iter().filter(|r|r.oldest().proof.is_none()).count(),
            "selection_unchanged":true,
            "path_counts":{"added":0,"lost":0,"retained":retained,"deletions":0},
            "peers_must_rejoin":true,
            "source_mode":source.mode(),"mode":crate::sync::protection_mode(source.signing.is_some(),self.encryption.is_some()),
            "scope":scope,"plaintext_exposure":self.encryption.is_none(),
            "plaintext_source_retained":source.encryption.is_none(),
            "added":after.difference(&before).collect::<Vec<_>>(),
            "retained":after.intersection(&before).collect::<Vec<_>>(),
            "removed":before.difference(&after).collect::<Vec<_>>(),
            "activated":false,
            "warning":"All revisions go to the new audience. Pause writers. Keep the original archive. Existing copies remain readable to their previous recipients."
        });
        let token = token_of(
            &json!({"report":report,"from":source,"to":self,"old_id":old_id,"new_id":new_id}),
        )?;
        report["expect"] = json!(token);
        Ok(report)
    }

    fn prepare_successor(
        &self,
        source: &Self,
        history: &[Revision],
        token: &str,
        parent: &Path,
    ) -> Result<Prepared> {
        let signing = source
            .signing
            .as_ref()
            .map(|_| Policy::create(&self.state, 0, receipt(&[])?))
            .transpose()?;
        let mut candidate = self.clone();
        candidate.signing = signing;
        // Scratch, upload receipts and validation trees must stay outside
        // the fresh state so a crash cannot block the next retry or restore.
        let scratch = Scratch(tempfile::tempdir_in(parent)?);
        let repo = Repository::new(scratch.path());
        repo.init()?;
        let generation = Generation::default();
        store(source, source.client(None)?.target).download(&generation, &repo, history, 0)?;
        let staged = tempfile::tempdir_in(parent)?;
        let objects_dir = staged.path().join("objects");
        fs::create_dir(&objects_dir)?;
        let target = store(&candidate, &objects_dir);
        target.init()?;
        let scope = self.client_for(staged.path()).scope()?;
        let mut published = Vec::new();
        for old in history {
            let bytes = repo.load(&old.commit, &self.id)?;
            files::validate(
                parent,
                &self.project,
                &self.client_for(&self.state).roots,
                self.rules.as_deref(),
                self.includes_nested(),
                &bytes,
            )?;
            let mut item = old.clone();
            item.original = Some(Box::new(old.clone()));
            item.schema = 2;
            item.proof = None;
            item.scope = scope.clone();
            item.mode = candidate.mode().to_owned();
            if !target.publish_with_signing_state(
                &generation,
                &repo,
                &mut item,
                &published,
                &self.state,
            )? {
                return Err(CHANGED);
            }
            published.push(item);
        }
        let head = receipt(&published)?;
        if receipt(&target.history(&scope, &generation)?)? != head {
            return Err(INVALID);
        }
        let objects = archive_objects(&objects_dir, &published)?;
        let prepared = Prepared {
            token: token.to_owned(),
            signing: candidate.signing,
            objects,
            head,
        };
        // Keep the exact encrypted bytes for retries. Re-encrypting would
        // change object names and make a lost acknowledgement ambiguous.
        retain(&staged.path().join("prepared.json"), &encode(&prepared)?)?;
        let spool = parent.join("successor.pending");
        if spool.try_exists()? {
            return Err(CHANGED);
        }
        fs::rename(staged.path(), spool)?;
        let _ = staged.keep();
        Ok(prepared)
    }

    pub fn migrate_protection(
        &mut self,
        from: &Path,
        destination: &Path,
        expect: Option<&str>,
        dangerous: bool,
    ) -> Result<Value> {
        let (project, file) = discover(Some(from), false)?;
        let source = Self::read_profile(project, file)?;
        if source.require_uac
            || self.require_uac
            || source.connector.is_some()
            || self.connector.is_some()
            || source.signing.as_ref().is_some_and(Policy::has_limits)
        {
            return fail("PROTECTION_TRANSITION_UNSUPPORTED");
        }
        if self.signing.is_some()
            || self.unsigned_origin.is_some()
            || self.remote.is_some()
            || self.state.join("journal.json").try_exists()?
        {
            return fail("FRESH_PROFILE_REQUIRED");
        }
        if self.encryption.is_none() && source.encryption.is_none() {
            return fail("ENCRYPTION_POLICY_REQUIRED");
        }
        if self.encryption.is_some() && dangerous {
            return fail("INVALID_ENCRYPTION_POLICY");
        }
        let parent = self.file.parent().ok_or(INVALID)?;
        let dst = target_path(destination, &self.id)?;
        for p in [
            source.project.as_path(),
            &source.state,
            source.file.parent().ok_or(INVALID)?,
            source.client(None)?.target,
        ] {
            for q in [&self.state, &self.project, parent] {
                separate(p, q)?;
            }
        }
        let _source_lock = source.lock_settings()?;
        let _lock = self.lock_transition()?;
        self.check_encryption_setup()?;
        super::super::check_fresh_state(&self.state, source.signing.is_some())?;
        let mut candidate = self.clone();
        candidate.prepare_remote("origin", &dst)?;
        let history = source.transition_source()?;
        let mut report = self.plan_transition(&source, &dst, &history)?;
        let token = report["expect"].as_str().ok_or(INVALID)?.to_string();
        let spool = parent.join("successor.pending");
        let retry = spool.try_exists()?;
        if !retry && fs::read_dir(&dst)?.next().is_some() {
            return fail("TARGET_NOT_EMPTY");
        }
        let Some(expected) = expect else {
            report["resume"] = json!(retry);
            return Ok(report);
        };
        if expected != token {
            return Err(CHANGED);
        }
        if self.encryption.is_none() && !dangerous {
            return fail("DANGEROUS_PLAINTEXT_REQUIRED");
        }
        let prepared = if retry {
            selection::project_directory(&spool)?;
            let previous: Prepared = serde_json::from_slice(&read(&spool.join("prepared.json"))?)
                .map_err(|_| INVALID)?;
            if previous.token != token {
                return Err(CHANGED);
            }
            previous
        } else {
            self.prepare_successor(&source, &history, &token, parent)?
        };
        candidate.signing = prepared.signing;
        if candidate.signing.is_some() != source.signing.is_some() {
            return Err(INVALID);
        }
        let objects_dir = selection::project_directory(&spool.join("objects"))?;
        let staged = store(&candidate, &objects_dir);
        let scope = candidate.client(None)?.scope()?;
        let generation = Generation::default();
        let mapped = staged.history(&scope, &generation)?;
        if receipt(&mapped)? != prepared.head || mapped.len() != history.len() {
            return Err(INVALID);
        }
        for (old, new) in history.iter().zip(&mapped) {
            if old.commit != new.commit
                || encode(old)? != encode(new.original.as_deref().ok_or(INVALID)?)?
            {
                return Err(INVALID);
            }
        }
        // Never trust a persisted filename list as authority to traverse paths.
        let expected_objects = archive_objects(&objects_dir, &mapped)?;
        if expected_objects != prepared.objects {
            return Err(CHANGED);
        }
        let recheck = || -> Result<()> {
            super::super::check_fresh_state(&self.state, source.signing.is_some())?;
            if let Some(policy) = &candidate.signing {
                crate::exchange::device_key(&candidate.state, &policy.public_key)?;
            }
            let active = source.transition_source()?;
            if self.plan_transition(&source, &dst, &active)?["expect"] != token {
                return Err(CHANGED);
            }
            Ok(())
        };
        recheck()?;
        copy_objects(&objects_dir, &dst, &expected_objects)?;
        let verified = store(&candidate, &dst);
        let published = verified.history(&scope, &generation)?;
        if receipt(&published)? != prepared.head {
            return Err(INVALID);
        }
        let scratch = Scratch(tempfile::tempdir_in(parent)?);
        let restored = Repository::new(scratch.path());
        restored.init()?;
        verified.download(&generation, &restored, &published, 0)?;
        let original_path = source.state.join("history.git");
        let original = Repository::new(&original_path);
        for r in &history {
            if restored.load(&r.commit, &self.id)? != original.load(&r.commit, &self.id)? {
                return fail("RESTORE_MISMATCH");
            }
        }
        drop(scratch);
        recheck()?;
        // The first restore has no applied journal yet. Retain the fully
        // verified prefix independently of the untrusted destination.
        if let Some(policy) = candidate.signing.take() {
            candidate.signing = Some(Policy::checkpoint(
                policy.archive,
                history.len(),
                prepared.head.clone(),
                policy.public_key,
                0,
            )?);
        } else {
            candidate.unsigned_origin = Some((history.len(), prepared.head.clone()));
        }
        candidate.persist(true)?;
        report["activated"] = json!(true);
        report["head"] = json!(prepared.head);
        report["verified_revisions"] = json!(history.len());
        // Remove only locally staged files whose identity was just verified.
        for (name, hash) in &expected_objects {
            let path = objects_dir.join(name);
            if read(&path).is_ok_and(|bytes| digest(&bytes) == *hash) {
                let _ = fs::remove_file(path);
            }
        }
        let _ = fs::remove_dir(&objects_dir);
        let _ = fs::remove_file(spool.join("prepared.json"));
        report["cleanup_pending"] = json!(fs::remove_dir(&spool).is_err());
        *self = candidate;
        self.record_change("encryption.migrate", Value::Null, json!(self.signing))?;
        Ok(report)
    }
}
