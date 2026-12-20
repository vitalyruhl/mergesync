use super::*;
use serde_json::{Value, json};

impl Profile {
    pub(crate) fn includes_nested(&self) -> bool {
        self.nested_ignore == Some(true)
    }

    pub fn selected_status(&self) -> Result<crate::Status> {
        let roots = self.roots.iter().map(String::as_str).collect::<Vec<_>>();
        crate::selected_status(
            &self.project,
            &roots,
            self.rules.as_deref(),
            self.includes_nested(),
        )
    }

    // Never cross an unbound marker unless every such marker is ordinary selected data.
    pub(super) fn covers_markers(&self, markers: &[PathBuf]) -> Result<bool> {
        if !self.includes_nested() {
            return Ok(false);
        }
        let status = self.selected_status()?;
        Ok(markers.iter().all(|m| {
            status
                .files
                .iter()
                .any(|f| self.project.join(&f.path) == *m)
        }))
    }

    /// Only read the host binding. Never use paths supplied by an invalid profile.
    pub fn diagnose() -> Result<Value> {
        match Self::load() {
            Ok(p) => p.upgrade_preview(),
            Err(Error::Sync("NOT_CONFIGURED")) => {
                Ok(json!({"reason":"NOT_CONFIGURED","ready":false}))
            }
            Err(Error::Sync("INVALID_CONFIG")) => {
                let (project, local) = discover(None, false)?;
                let path = if approval::active(&project)? {
                    approval::path(&project)?
                } else {
                    local
                };
                selection::project_directory(path.parent().ok_or(Error::UnsafePath)?)?;
                let data = read(&path)?;
                let invalid = |reason: &str| json!({"ready":false,"reason":reason,"decision_required":true,"next":"review local profile"});
                let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(&data) else {
                    return Ok(invalid("INVALID_CONFIG"));
                };
                if obj
                    .get("schema")
                    .and_then(Value::as_u64)
                    .is_some_and(|n| n > 2)
                {
                    return Ok(invalid("FUTURE_SCHEMA"));
                }
                for key in [
                    "schema",
                    "project",
                    "id",
                    "roots",
                    "state",
                    "format",
                    "nested_ignore",
                ] {
                    if key == "nested_ignore" && obj.get("schema") != Some(&json!(2)) {
                        continue;
                    }
                    if !obj.contains_key(key) {
                        let mut report = invalid("MISSING_FIELD");
                        report["field"] = json!(key);
                        return Ok(report);
                    }
                }
                if obj.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "schema"
                            | "project"
                            | "id"
                            | "roots"
                            | "state"
                            | "format"
                            | "rules"
                            | "remote"
                            | "saves"
                            | "require_UAC"
                            | "nested_ignore"
                            | "signing"
                            | "encryption"
                            | "encryption_pending"
                            | "unsigned_origin"
                            | "connector"
                    )
                }) {
                    return Ok(invalid("UNKNOWN_FIELD"));
                }
                Ok(invalid("INVALID_CONFIG"))
            }
            Err(e) => Err(e),
        }
    }

    pub fn upgrade_preview(&self) -> Result<Value> {
        let mut candidate = self.clone();
        candidate.nested_ignore = Some(true);
        let selected = candidate.selected_status()?;
        let mut paths: Vec<_> = selected
            .files
            .iter()
            .filter(|f| f.path.ends_with("/.syncignore"))
            .map(|f| &f.path)
            .collect();
        let count = paths.len();
        paths.truncate(50);
        let journal = self.state.join("journal.json");
        let bound = journal.try_exists()?;
        let revision = if bound {
            Some(digest(&read(&journal)?))
        } else {
            None
        };
        let review = super::super::digest(&super::super::encode(&(
            self,
            selected.fingerprint(),
            self.client_for(&self.state).scope()?,
            revision,
        ))?);
        Ok(
            json!({"schema":self.schema, "nested_ignore":self.nested_ignore,
            "ready":true, "review":review, "next":"mergesync config upgrade --dry-run",
            "decision_required":self.nested_ignore.is_none(),
            "choices":["legacy","include","cancel"], "selected_if_enabled":paths,
            "count":count,"truncated":count>paths.len(),
            "history_bound":bound,
            "requires_compatible_peers":true}),
        )
    }

    pub fn upgrade(&mut self, include: bool, reviewed: Option<&Value>) -> Result<()> {
        let _lock = self.lock_settings()?;
        if let Some(expected) = reviewed
            && &self.upgrade_preview()?["review"] != expected
        {
            return fail("PROFILE_CHANGED");
        }
        if self.nested_ignore == Some(include) {
            return Ok(());
        }
        if let Some(j) = self.client_for(&self.state).local_journal()?
            && (!j.pending.is_empty() || j.conflict.is_some() || j.applying.is_some())
        {
            return fail("PENDING_WORK");
        }
        let mut candidate = self.clone();
        candidate.schema = 2;
        candidate.nested_ignore = Some(include);
        candidate.check_selection()?;
        // A newly joined client can have a remote history but no local journal yet.
        if candidate.remote.is_some() && self.includes_nested() != include {
            candidate.client(None)?.checked_timeline()?;
        }
        candidate.persist(true)?;
        *self = candidate;
        Ok(())
    }
}
