//! Local coverage and review hints, independent of remote freshness.
use super::{Profile, Result, Value, json};
use crate::{
    Selection, Status,
    selection::{self, Inventory},
    sync::{Changes, Repository, digest},
};

impl Profile {
    pub fn coverage_report(&self) -> Result<Value> {
        let (_, _, coverage) = self.review_selection()?;
        Ok(coverage)
    }

    pub(super) fn review_selection(&self) -> Result<(Status, Inventory, Value)> {
        let mut inventory = Inventory::default();
        let roots: Vec<_> = self.roots.iter().map(String::as_str).collect();
        let status = selection::scan(
            &self.project,
            &roots,
            self.rules.as_deref(),
            self.includes_nested(),
            Some(&mut inventory),
        )?;
        let mut warnings = Vec::new();
        let mut report = json!({
            "schema_version":1,
            "review_only":true,
            "selection":status.selection.label(),
            "selected":status.files.len(),
            "unlisted":inventory.unlisted,
            "uninspected":{"directories":inventory.directories,"filtered":inventory.filtered},
            "truncated":inventory.truncated,
            "applied":null,
            "first_revision_pending":null,
            "added":null,
            "modified":null,
            "deleted":null,
        });
        if inventory.unlisted > 0 {
            warnings.push("UNLISTED_FILES");
        }
        if status.selection != Selection::Ready {
            warnings.push(status.selection.label());
        } else {
            // A bad or incompatible journal is never equivalent to r0. Keep
            // local review available without inventing a baseline or a diff.
            if let Err(error) = self.compare_baseline(&status, &mut report, &mut warnings) {
                warnings.push(error.code());
            }
        }
        report["warnings"] = json!(warnings);
        Ok((status, inventory, report))
    }

    fn compare_baseline(
        &self,
        status: &Status,
        report: &mut Value,
        warnings: &mut Vec<&'static str>,
    ) -> Result<()> {
        let client = self.client_for(&self.state);
        let journal = client.local_journal()?;
        let base = journal.as_ref().and_then(|j| j.base.as_deref());
        let mut old = match base {
            Some(id) => Repository::new(&self.state.join("history.git")).load(id, &self.id)?,
            None => Default::default(),
        };
        let mut diff = Changes::default();
        for file in &status.files {
            match old.remove(&file.path) {
                Some(previous) if digest(&previous) != file.sha256 => {
                    diff.modified.push(file.path.clone());
                }
                None => diff.added.push(file.path.clone()),
                _ => {}
            }
        }
        diff.deleted = old.into_keys().collect();
        report["applied"] = json!(journal.as_ref().map_or(0, |j| j.applied));
        report["first_revision_pending"] = json!(base.is_none());
        report["added"] = json!(diff.added.len());
        report["modified"] = json!(diff.modified.len());
        report["deleted"] = json!(diff.deleted.len());
        if let Some(reason) = diff.deletion_warning() {
            warnings.push(reason);
            if !diff.added.is_empty() || report["unlisted"] != 0 {
                warnings.push("POSSIBLE_RENAME");
            }
        }
        Ok(())
    }
}
