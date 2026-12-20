//! Local trust anchors for ordinary, multi-publisher histories.
use super::*;
use crate::{
    exchange::{
        device_key, new_device_key,
        snapshot::{decode, hex},
    },
    sync::{Revision, encode, protection_mode, receipt},
};
use ed25519_dalek::{Signature, Signer, VerifyingKey};
use serde_json::{Value, json};
use std::collections::BTreeSet;
mod access;

const BAD: Error = Error::Sync("INVALID_SIGNING_POLICY");
const INVALID: Error = Error::Sync("INVALID_SIGNATURE");

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub(crate) archive: String,
    pub(in crate::sync) public_key: String,
    trusted: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    write_limits: std::collections::BTreeMap<String, Vec<String>>,
    pinned: usize,
    head: String,
    pub(crate) legacy: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Proof {
    archive: String,
    pub(in crate::sync) signer: String,
    predecessor: String,
    signature: String,
}

fn public(key: &str) -> Result<VerifyingKey> {
    let k = VerifyingKey::from_bytes(&decode::<32>(key).map_err(|_| BAD)?).map_err(|_| BAD)?;
    if k.is_weak() {
        return Err(BAD);
    }
    Ok(k)
}

fn predecessor(previous: Option<&Revision>) -> Result<String> {
    Ok(digest(&encode(&previous)?))
}

// A domain tag separates sync records from one-way exchange envelopes.
// The commit and source fields also determine the exact parent list on import.
fn message(item: &Revision) -> Result<Vec<u8>> {
    let mut unsigned = item.clone();
    unsigned.proof.as_mut().ok_or(INVALID)?.signature.clear();
    encode(&("mergesync/sync/3", unsigned))
}

impl Policy {
    // A preserved publisher statement proves who signed those bytes. The
    // reviewed source checkpoint is still required to establish prior trust.
    pub(in crate::sync) fn verify_originals(
        mut item: &Revision,
        mut previous: Option<&Revision>,
    ) -> Result<()> {
        while let Some(original) = item.original.as_deref() {
            previous = previous.and_then(|p| p.original.as_deref());
            let signed = original.proof.is_some();
            if original.revision != item.revision
                || original.project != item.project
                || original.previous != item.previous
                || original.commit != item.commit
                || original.source != item.source
                || original.events != item.events
                || original
                    .captured_at
                    .is_some_and(|t| Some(t) != item.captured_at)
                || original.revision > 1 && previous.is_none()
                || previous
                    .is_some_and(|p| p.scope != original.scope || p.proof.is_some() && !signed)
                || !matches!(
                    (original.schema, original.captured_at, original.published_at),
                    (1, None, None) | (2 | 3, Some(_), Some(_))
                )
                || signed != (original.schema == 3)
                || original.mode != protection_mode(signed, false)
                    && original.mode != protection_mode(signed, true)
                || decode::<32>(&original.bundle_sha256).is_err()
                || decode::<32>(&original.scope).is_err()
            {
                return Err(INVALID);
            }
            if let Some(proof) = &original.proof {
                if decode::<32>(&proof.archive).is_err()
                    || proof.predecessor != predecessor(previous)?
                    || previous
                        .and_then(|p| p.proof.as_ref())
                        .is_some_and(|p| p.archive != proof.archive)
                {
                    return Err(INVALID);
                }
                proof.verify(original)?;
            }
            item = original;
        }
        Ok(())
    }
    pub(super) fn checkpoint(
        archive: String,
        pinned: usize,
        head: String,
        public_key: String,
        legacy: usize,
    ) -> Result<Self> {
        let policy = Self {
            archive,
            trusted: BTreeSet::from([public_key.clone()]),
            write_limits: Default::default(),
            public_key,
            pinned,
            head,
            legacy,
        };
        policy.validate()?;
        Ok(policy)
    }
    pub(super) fn create(state: &Path, legacy: usize, head: String) -> Result<Self> {
        let public_key = new_device_key(state)?;
        Ok(Self {
            archive: digest(&encode(&("mergesync/archive/1", &public_key, &head))?),
            trusted: BTreeSet::from([public_key.clone()]),
            write_limits: Default::default(),
            public_key,
            pinned: legacy,
            legacy,
            head,
        })
    }
    pub(super) fn validate(&self) -> Result<()> {
        decode::<32>(&self.archive).map_err(|_| BAD)?;
        decode::<32>(&self.head).map_err(|_| BAD)?;
        if self.legacy > self.pinned
            || !self.trusted.contains(&self.public_key)
            || self.trusted.len() > 128
            || (self.pinned == 0 && self.head != receipt(&[])?)
        {
            return Err(BAD);
        }
        for key in &self.trusted {
            public(key)?;
        }
        self.validate_limits()?;
        Ok(())
    }
    pub(in crate::sync) fn verify(&self, history: &[Revision]) -> Result<()> {
        self.validate()?;
        let prefix = history
            .get(..self.pinned)
            .ok_or(Error::Sync("SIGNING_ROLLBACK"))?;
        if receipt(prefix)? != self.head {
            return fail("SIGNING_CHECKPOINT_MISMATCH");
        }
        for (i, item) in history.iter().enumerate().skip(self.legacy) {
            let proof = item.proof.as_ref().ok_or(INVALID)?;
            if proof.archive != self.archive
                || proof.predecessor != predecessor(history[..i].last())?
            {
                return Err(INVALID);
            }
            // A pinned prefix has independent approval by its exact receipt.
            // Retiring a signer only removes authority for future revisions.
            if i >= self.pinned && !self.trusted.contains(&proof.signer) {
                return fail("UNTRUSTED_SIGNER");
            }
            proof.verify(item)?;
        }
        Ok(())
    }
    pub(in crate::sync) fn sign(
        &self,
        state: &Path,
        item: &mut Revision,
        history: &[Revision],
    ) -> Result<()> {
        self.verify(history)?;
        if item.revision != history.len() + 1 {
            return Err(INVALID);
        }
        let key = device_key(state, &self.public_key)?;
        item.schema = 3;
        item.proof = Some(Proof {
            archive: self.archive.clone(),
            signer: self.public_key.clone(),
            predecessor: predecessor(history.last())?,
            signature: String::new(),
        });
        let signature = key.sign(&message(item)?);
        item.proof.as_mut().ok_or(INVALID)?.signature = hex(&signature.to_bytes());
        Ok(())
    }
}

impl Proof {
    fn verify(&self, item: &Revision) -> Result<()> {
        let signature = Signature::from_bytes(&decode::<64>(&self.signature).map_err(|_| INVALID)?);
        public(&self.signer)?
            .verify_strict(&message(item)?, &signature)
            .map_err(|_| INVALID)
    }
}

impl Profile {
    pub fn mode(&self) -> &'static str {
        protection_mode(self.signing.is_some(), self.encryption.is_some())
    }
    pub(super) fn require_unsigned(&self) -> Result<()> {
        self.require_connector()?;
        if self.encryption.is_some() {
            return fail("ENCRYPTED_OPERATION_UNSUPPORTED");
        }
        self.require_no_signer()
    }
    pub(super) fn require_no_signer(&self) -> Result<()> {
        if self.signing.is_some() {
            return fail("SIGNED_OPERATION_UNSUPPORTED");
        }
        Ok(())
    }
    fn require_fresh(&self) -> Result<()> {
        self.check_encryption_setup()?;
        self.require_no_signer()?;
        if self.remote.is_some() || self.state.join("journal.json").try_exists()? {
            return fail("FRESH_PROFILE_REQUIRED");
        }
        Ok(())
    }
    pub fn create_signed_remote(&mut self, name: &str, path: &Path) -> Result<()> {
        let _lock = self.lock_settings()?;
        self.require_fresh()?;
        self.prepare_remote(name, path)?;
        let target = &self.remote.as_ref().ok_or(BAD)?.target;
        selection::directory(target)?;
        if fs::read_dir(target)?.next().is_some() {
            return fail("TARGET_NOT_EMPTY");
        }
        if self.require_uac {
            return fail("SIGNED_PROTECTED_SETUP_UNSUPPORTED");
        }
        self.signing = Some(Policy::create(&self.state, 0, receipt(&[])?)?);
        let store = Store {
            encryption: self.encryption.as_ref(),
            signing: self.signing.as_ref(),
            path: target,
            id: &self.id,
        };
        store.init()?;
        self.persist(true)?;
        self.record_change("signing.create", Value::Null, json!(self.signing))
    }
    pub(super) fn verified_receipt(&self) -> Result<(usize, String)> {
        let client = self.client(None)?;
        let (generation, history) = client.checked_timeline()?;
        if generation != super::super::Generation::default() {
            return fail("SIGNED_GENERATION_UNSUPPORTED");
        }
        Store {
            path: client.target,
            id: client.id,
            encryption: client.encryption,
            signing: client.signing,
        }
        .verify(&generation, &history)?;
        Ok((history.len(), receipt(&history)?))
    }
    pub(super) fn signing_report(&self, revision: usize, head: &str) -> Value {
        let mut data =
            json!({"project":self.id,"mode":self.mode(),"revision":revision,"head":head});
        if let Some(p) = &self.signing {
            data["archive"] = json!(p.archive);
            data["public_key"] = json!(p.public_key);
            data["trusted"] = json!(p.trusted);
            if !p.write_limits.is_empty() {
                data["write_limits"] = json!(p.write_limits);
            }
            data["legacy"] = json!(p.legacy);
        }
        data
    }
    fn enable_signing(&mut self, expected: &str) -> Result<Value> {
        if self.encryption.is_some() {
            return fail("ENCRYPTED_OPERATION_UNSUPPORTED");
        }
        // Persist the key and anchor before replacing the shared marker. A
        // failed second write leaves ordinary transfers blocked. Only a retry
        // for the original checkpoint may finish this local transition.
        let mut unsigned = self.clone();
        unsigned.signing = None;
        let (n, head) = unsigned.verified_receipt()?;
        if head != expected {
            return fail("SIGNING_CHECKPOINT_MISMATCH");
        }
        let client = unsigned.client(None)?;
        let journal = client
            .local_journal()?
            .ok_or(Error::Sync("VERIFIED_HISTORY_REQUIRED"))?;
        if n == 0 || journal.applied != n {
            return fail("VERIFIED_HISTORY_REQUIRED");
        }
        if journal.applying.is_some()
            || journal.conflict.is_some()
            || !journal.pending.is_empty()
            || journal.recheck.is_some()
        {
            return fail("PENDING_WORK");
        }
        if let Some(p) = &self.signing {
            if p.legacy != n
                || p.pinned != n
                || p.head != head
                || p.archive != digest(&encode(&("mergesync/archive/1", &p.public_key, &head))?)
            {
                return Err(BAD);
            }
            device_key(&self.state, &p.public_key)?;
        } else {
            self.signing = Some(Policy::create(&self.state, n, head.clone())?);
            self.persist(true)?;
            self.record_change("signing.enable", Value::Null, json!(self.signing))?;
        }
        if unsigned.verified_receipt()? != (n, head.clone()) {
            return fail("SIGNING_CHECKPOINT_MISMATCH");
        }
        Store {
            encryption: self.encryption.as_ref(),
            signing: self.signing.as_ref(),
            path: client.target,
            id: client.id,
        }
        .seal_legacy()?;
        if self.verified_receipt()? != (n, head.clone()) {
            return fail("SIGNING_CHECKPOINT_MISMATCH");
        }
        Ok(self.signing_report(n, &head))
    }
    pub fn signing_status(&self) -> Result<Value> {
        let (n, head) = self.verified_receipt()?;
        Ok(self.signing_report(n, &head))
    }

    pub fn signing_command(&mut self, args: &[&str]) -> Result<Value> {
        if let ["status"] = args {
            return self.signing_status();
        }
        let _lock = self.lock_settings()?;
        if self.require_uac {
            return fail("SIGNED_PROTECTED_SETUP_UNSUPPORTED");
        }
        let before = json!(self.signing);
        match args {
            ["join", archive, n, head, key] | ["join", archive, n, head, key, _] => {
                self.require_fresh()?;
                public(key)?;
                decode::<32>(archive).map_err(|_| BAD)?;
                decode::<32>(head).map_err(|_| BAD)?;
                let pinned = n.parse().map_err(|_| BAD)?;
                let legacy = args.get(5).unwrap_or(&"0").parse().map_err(|_| BAD)?;
                if legacy > pinned
                    || (legacy != 0 && self.encryption.is_some())
                    || (pinned == 0 && *head != receipt(&[])?)
                {
                    return Err(BAD);
                }
                let own = new_device_key(&self.state)?;
                self.signing = Some(Policy {
                    archive: archive.to_string(),
                    public_key: own.clone(),
                    trusted: BTreeSet::from([own, key.to_string()]),
                    write_limits: Default::default(),
                    pinned,
                    head: head.to_string(),
                    legacy,
                });
            }
            ["trust", key] => {
                public(key)?;
                let p = self.signing.as_mut().ok_or(BAD)?;
                if !p.write_limits.is_empty() {
                    return fail("ACCESS_REVIEW_REQUIRED");
                }
                p.trusted.insert(key.to_string());
            }
            ["enable", expected] => return self.enable_signing(expected),
            ["revoke", _, expected] | ["rotate", expected] => {
                let (n, head) = self.verified_receipt()?;
                if head != *expected {
                    return fail("SIGNING_CHECKPOINT_MISMATCH");
                }
                let journal = self.client(None)?.local_journal()?;
                if journal.as_ref().is_some_and(|j| {
                    j.applying.is_some()
                        || j.conflict.is_some()
                        || !j.pending.is_empty()
                        || j.recheck.is_some()
                }) {
                    return fail("PENDING_WORK");
                }
                let p = self.signing.as_mut().ok_or(BAD)?;
                if args[0] == "rotate" {
                    let new = new_device_key(&self.state)?;
                    p.trusted.remove(&p.public_key);
                    if let Some(paths) = p.write_limits.remove(&p.public_key) {
                        p.write_limits.insert(new.clone(), paths);
                    }
                    p.trusted.insert(new.clone());
                    p.public_key = new;
                } else if args[1] == p.public_key || !p.trusted.remove(args[1]) {
                    return Err(BAD);
                } else {
                    p.write_limits.remove(args[1]);
                }
                p.pinned = n;
                p.head = head;
            }
            _ => return Err(BAD),
        }
        let p = self.signing.as_ref().ok_or(BAD)?;
        p.validate()?;
        self.persist(true)?;
        self.record_change(&format!("signing.{}", args[0]), before, json!(p))?;
        Ok(self.signing_report(p.pinned, &p.head))
    }
}
