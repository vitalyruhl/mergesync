//! A signed, encrypted file mirror. A provider can supply opaque objects, never
//! paths to follow, keys, destination overrides or an instruction to apply data.
use super::*;
use crate::sync::{Revision, store::MARKER};
use std::collections::BTreeSet;

const CHANGED: Error = Error::Sync("CONNECTOR_TARGET_CHANGED");
const INVALID: Error = Error::Sync("CONNECTOR_INVALID_INVENTORY");

pub(super) struct Head {
    count: usize,
    digest: String,
    marker: String,
    committed: BTreeSet<String>,
}

fn manifest(slot: usize) -> String {
    if slot == 0 {
        MARKER.to_string()
    } else {
        format!("{slot:016}.json")
    }
}

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn save_new(path: &Path, bytes: &[u8]) -> Result<()> {
    if (path.try_exists()? || !save(path, bytes, false)?) && read(path)? != bytes {
        return Err(CHANGED);
    }
    Ok(())
}

impl Session {
    fn inventory(&self) -> Result<(usize, BTreeSet<String>)> {
        let objects = self.list()?;
        let count = objects.len();
        let mut names: BTreeSet<_> = objects.into_iter().collect();
        if names.len() != count || !names.remove(MARKER) {
            return Err(INVALID);
        }
        let mut slot = 0;
        while names.remove(&manifest(slot + 1)) {
            slot += 1;
        }
        // Orphaned bundles may be present after an interrupted publication.
        // Never request one without a corresponding manifest.
        if !names
            .iter()
            .all(|s| s.strip_suffix(".bundle").is_some_and(hash))
        {
            return Err(INVALID);
        }
        Ok((slot, names))
    }

    fn verify_head(&self, head: &Head) -> Result<()> {
        let (count, names) = self.inventory()?;
        if count != head.count
            || !head.committed.is_subset(&names)
            || digest(&self.retrieve(MARKER)?) != head.marker
            || (count != 0 && digest(&self.retrieve(&manifest(count))?) != head.digest)
        {
            return Err(CHANGED);
        }
        Ok(())
    }

    pub(super) fn refresh(&self) -> Result<()> {
        let profile = &self.profile;
        let encryption = profile.encryption.as_ref().ok_or(BAD)?;
        let target = &profile.remote.as_ref().ok_or(BAD)?.target;
        local_disk(target)?;
        selection::project_directory(target)?;
        let temp = tempfile::tempdir_in(profile.location().parent().ok_or(BAD)?)?;
        let stage = temp.path();
        let (count, bundles) = self.inventory()?;
        let marker = self.retrieve(MARKER)?;
        if read(&target.join(MARKER))? != marker {
            return Err(CHANGED);
        }
        save_new(&stage.join(MARKER), &marker)?;
        let mut head = Head {
            count,
            digest: digest(&marker),
            marker: digest(&marker),
            committed: BTreeSet::new(),
        };
        for slot in 1..=count {
            let name = manifest(slot);
            let bytes = self.retrieve(&name)?;
            let local = target.join(&name);
            if local.try_exists()? && read(&local)? != bytes {
                return Err(CHANGED);
            }
            let item: Revision =
                serde_json::from_slice(&encryption.open(&bytes)?).map_err(|_| INVALID)?;
            let bundle = format!("{}.bundle", item.bundle_sha256);
            if !bundles.contains(&bundle) {
                return Err(INVALID);
            }
            let opaque = self.retrieve(&bundle)?;
            if digest(&opaque) != item.bundle_sha256 {
                return fail("CONNECTOR_READBACK_FAILED");
            }
            head.digest = digest(&bytes);
            save_new(&stage.join(&bundle), &opaque)?;
            head.committed.insert(bundle);
            save_new(&stage.join(name), &bytes)?;
        }
        self.verify_head(&head)?;
        // No callback can publish a working file. First validate the private
        // candidate with the ordinary marker, scope, signature and journal checks.
        let _settings = profile.lock_settings()?;
        self.staging.replace(Some(stage.into()));
        let candidate = profile.client_for(stage).checked_timeline();
        self.staging.take();
        let (generation, history) = candidate?;
        let store = Store {
            path: stage,
            id: &profile.id,
            signing: profile.signing.as_ref(),
            encryption: Some(encryption),
        };
        store.verify(&generation, &history)?;
        // A missing remote suffix is a rollback, even when a client has
        // fetched newer revisions without applying them yet.
        let (_, prior) = profile.client(None)?.checked_timeline()?;
        if prior.len() > count {
            return Err(CHANGED);
        }
        for item in history {
            for name in [
                format!("{}.bundle", item.bundle_sha256),
                manifest(item.revision),
            ] {
                save_new(&target.join(&name), &read(&stage.join(name))?)?;
            }
        }
        self.head.replace(Some(head));
        Ok(())
    }
}

fn active(target: &Path, id: &str) -> Result<Option<Rc<Session>>> {
    let active = ACTIVE.with_borrow(Clone::clone);
    if let Some(session) = &active {
        let profile = &session.profile;
        if profile.id != id || profile.remote.as_ref().ok_or(BAD)?.target != target {
            return Err(BAD);
        }
        profile.check_connector_binding()?;
    }
    Ok(active)
}

pub(in crate::sync) fn publish(
    target: &Path,
    id: &str,
    bundle_name: &str,
    bundle: &[u8],
    manifest_name: &str,
    bytes: &[u8],
) -> Result<()> {
    let Some(session) = active(target, id)? else {
        return Ok(());
    };
    if session.config.transfer.is_none() {
        return session.check_source();
    }
    let mut slot = session.head.borrow_mut();
    let head = slot.as_mut().ok_or(BAD)?;
    if bundle_name != format!("{}.bundle", digest(bundle))
        || manifest_name != manifest(head.count + 1)
        || digest(&read(&target.join(manifest(head.count)))?) != head.digest
    {
        return Err(CHANGED);
    }
    session.put(bundle_name, bundle, None)?;
    // A provider can take arbitrarily longer than the initial snapshot.
    // Publishing the numbered manifest is the irreversible commit point.
    session.check_source()?;
    session.put(manifest_name, bytes, Some(&head.digest))?;
    // The early bundle check prevents publishing incomplete input. Also
    // require the object to survive the provider's actual commit point.
    if session.retrieve(bundle_name)? != bundle {
        return fail("CONNECTOR_READBACK_FAILED");
    }
    head.count += 1;
    head.digest = digest(bytes);
    head.committed.insert(bundle_name.to_owned());
    Ok(())
}

pub(in crate::sync) fn recheck(target: &Path, id: &str) -> Result<()> {
    if let Some(session) = active(target, id)? {
        if session.config.transfer.is_some() {
            let slot = session.head.borrow();
            session.verify_head(slot.as_ref().ok_or(BAD)?)?;
        }
        session.check_source()?;
    }
    Ok(())
}

pub(in crate::sync) fn recheck_after_apply(target: &Path, id: &str) -> Result<()> {
    if let Some(session) = active(target, id)? {
        // The working bytes now intentionally match the applied revision.
        session
            .snapshot
            .as_ref()
            .ok_or(BAD)?
            .check_scope(&session.profile)?;
    }
    Ok(())
}
