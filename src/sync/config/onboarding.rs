//! Public enrollment metadata only. The receiver chooses the local paths,
//! reviews the checkpoint independently and explicitly accepts the preview.
use super::*;
use crate::sync::{Action, Generation, encode};
use serde_json::{Value, json};

const INVALID: Error = Error::Sync("INVALID_INVITATION");
const EXAMPLE: &[u8] = b"*.tmp\n";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Invitation {
    schema: u32,
    project: String,
    roots: Vec<String>,
    nested: bool,
    policy_sha256: String,
    archive: String,
    revision: usize,
    head: String,
    public_key: String,
    legacy: usize,
}

fn home_source() -> &'static str {
    if env::var_os("MERGESYNC_HOME").is_some() {
        "MERGESYNC_HOME"
    } else if cfg!(windows) {
        "LOCALAPPDATA"
    } else if env::var_os("XDG_STATE_HOME").is_some() {
        "XDG_STATE_HOME"
    } else {
        "HOME"
    }
}

impl Profile {
    pub(super) fn plan_directories(&self) -> Result<Vec<String>> {
        check_parent(self.file.parent().ok_or(Error::UnsafePath)?)
            .map_err(|e| e.setup("inspect", "profile"))?;
        check_parent(&self.state).map_err(|e| e.setup("inspect", "state"))?;
        selection::policy(&self.project).map_err(|e| e.setup("read", "policy"))?;
        let roots = self.roots.iter().map(String::as_str).collect::<Vec<_>>();
        selection::plan_roots(
            &self.project,
            &roots,
            self.rules.as_deref(),
            self.includes_nested(),
        )
        .map_err(|e| e.setup("validate", "selection"))
    }

    pub fn preview_init(
        project: Option<&Path>,
        id: Option<&str>,
        state: Option<&Path>,
        roots: &[&str],
        rules: Option<&Path>,
    ) -> Result<Value> {
        let (project, file) =
            discover(project, true).map_err(|e| e.setup("discover", "profile"))?;
        let profile =
            Self::new_profile(project, file, id, state, roots, rules, InitMode::Ordinary)?;
        let missing = profile.plan_directories()?;
        Ok(
            json!({"project":profile.id,"roots":profile.roots,"missing":missing,
            "policy_present":selection::policy(&profile.project)?.is_some(),
            "home_source":home_source(),"profile_exists":false,"state_exists":profile.state.try_exists()?,
            "write_access":"untested","dry_run":true}),
        )
    }

    pub fn invitation(&self) -> Result<Value> {
        if self.encryption.is_some() {
            return fail("ENCRYPTED_OPERATION_UNSUPPORTED");
        }
        if self.signing.is_none() || self.rules.is_some() || self.roots.is_empty() {
            return Err(INVALID);
        }
        let (revision, head) = self.verified_receipt()?;
        if revision == 0 {
            return Err(INVALID);
        }
        let signer = self.signing.as_ref().ok_or(INVALID)?;
        if signer.has_limits() {
            return fail("ACCESS_REVIEW_REQUIRED");
        }
        let policy = selection::local_rules(&self.project.join(".syncignore"))?;
        let invitation = Invitation {
            schema: 1,
            project: self.id.clone(),
            roots: self.roots.clone(),
            nested: self.includes_nested(),
            policy_sha256: digest(policy.as_bytes()),
            archive: signer.archive.clone(),
            revision,
            head,
            public_key: signer.public_key.clone(),
            legacy: signer.legacy,
        };
        serde_json::to_value(invitation).map_err(|_| INVALID)
    }

    pub fn join(file: &Path, target: &Path, expect: Option<&str>) -> Result<Value> {
        let raw = selection::local_rules(file).map_err(|e| e.setup("read", "invitation"))?;
        let invite: Invitation = serde_json::from_str(&raw).map_err(|_| INVALID)?;
        if invite.schema != 1
            || invite.revision == 0
            || invite.roots.is_empty()
            || invite.roots.len() > 256
        {
            return Err(INVALID);
        }
        let (project, binding) =
            discover(Some(Path::new(".")), true).map_err(|e| e.setup("discover", "profile"))?;
        let roots = invite.roots.iter().map(String::as_str).collect::<Vec<_>>();
        if roots
            .iter()
            .any(|r| r.len() > 4096 || r.split('/').count() > 128)
        {
            return Err(INVALID);
        }
        let mut candidate = Self::new_profile(
            project,
            binding,
            Some(&invite.project),
            None,
            &roots,
            None,
            InitMode::Ordinary,
        )?;
        if candidate.roots != invite.roots {
            return Err(INVALID);
        }
        candidate.nested_ignore = Some(invite.nested);
        candidate.schema = 2;
        let missing = candidate.plan_directories()?;
        if candidate.state.try_exists()? && fs::read_dir(&candidate.state)?.next().is_some() {
            return fail("STATE_NOT_EMPTY");
        }
        for root in &roots {
            let path = candidate.project.join(root);
            if path.try_exists()? && fs::read_dir(path)?.next().is_some() {
                return fail("RESTORE_REQUIRES_EMPTY_CLIENT");
            }
        }
        let policy_path = candidate.project.join(".syncignore");
        let create_policy = !marker(&candidate.project, ".syncignore")?;
        let bytes = if create_policy {
            if invite.policy_sha256 != digest(EXAMPLE) {
                return fail("SELECTION_REQUIRED");
            }
            EXAMPLE.to_vec()
        } else {
            selection::local_rules(&policy_path)?.into_bytes()
        };
        if digest(&bytes) != invite.policy_sha256 {
            return fail("SCOPE_CHANGED");
        }
        candidate.signing = Some(Policy::checkpoint(
            invite.archive.clone(),
            invite.revision,
            invite.head.clone(),
            invite.public_key.clone(),
            invite.legacy,
        )?);
        candidate.prepare_remote("origin", target)?;
        let client = candidate.client(None)?;
        let store = Store {
            encryption: client.encryption,
            signing: client.signing,
            path: client.target,
            id: client.id,
        };
        let scope = client.scope_for(bytes.clone())?;
        let (generation, history) = store
            .timeline(&scope)
            .map_err(|e| e.setup("verify", "archive"))?;
        if generation != Generation::default() || history.len() != invite.revision {
            return fail("SIGNING_CHECKPOINT_MISMATCH");
        }
        store
            .verify(&generation, &history)
            .map_err(|e| e.setup("verify", "archive"))?;
        let token = digest(&encode(&(
            "join-v1",
            &invite,
            &candidate.project,
            &candidate.file,
            client.target,
            &missing,
            create_policy,
        ))?);
        let Some(expected) = expect else {
            return Ok(
                json!({"dry_run":true,"invitation":invite,"home_source":home_source(),"write_access":"untested",
                "missing":missing,"create_policy":create_policy,"expect":token,
                "next":"Independently verify the publisher key, archive, revision, head, legacy count and local selection before accepting. Creates a local identity and restores files."}),
            );
        };
        if token != expected {
            return fail("INVITATION_CHANGED");
        }
        if create_policy && !save(&policy_path, &bytes, false)? {
            return fail("INVITATION_CHANGED");
        }
        let mut profile = Self::init(
            Some(&candidate.project),
            Some(&invite.project),
            None,
            &roots,
            None,
            None,
            InitMode::Ordinary,
        )?;
        if invite.nested {
            profile.upgrade(true, None)?;
        }
        if profile.client_for(client.target).scope()? != scope {
            return fail("SCOPE_CHANGED");
        }
        profile
            .signing_command(&[
                "join",
                &invite.archive,
                &invite.revision.to_string(),
                &invite.head,
                &invite.public_key,
                &invite.legacy.to_string(),
            ])
            .map_err(|e| e.setup("join", "state"))?;
        profile
            .add_remote("origin", client.target, false)
            .map_err(|e| e.setup("attach", "archive"))?;
        let applied = profile
            .client(None)?
            .execute_configured(Action::Restore(Some(invite.revision)))
            .map_err(|e| e.setup("restore", "selection"))?;
        let (revision, head) = profile.verified_receipt()?;
        if applied.applied != invite.revision || revision != invite.revision || head != invite.head
        {
            return fail("SIGNING_CHECKPOINT_MISMATCH");
        }
        let mut result = profile.signing_report(revision, &head);
        result["peer_authorization"] = json!("unconfirmed");
        result["next"] =
            json!("Confirm this public key independently with the publisher before publishing.");
        Ok(result)
    }
}
