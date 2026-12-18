//! Local receipts are independent from archive history and never travel with it.
use super::*;
use crate::sync::{encode, repository::Repository};

#[derive(Serialize)]
pub struct SaveOutcome {
    pub id: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<&'static str>,
}

#[derive(Serialize, Deserialize)]
struct LastAutomatic {
    at: chrono::DateTime<chrono::Utc>,
    status: String,
    error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    fingerprint: String,
    path: PathBuf,
    complete: bool,
}

fn fingerprint(data: &Files) -> Result<String> {
    let entries: Vec<_> = data
        .iter()
        .map(|(name, bytes)| (name, digest(bytes)))
        .collect();
    Ok(digest(&encode(&entries)?))
}

impl SaveRule {
    fn check_anchor(&self) -> Result<()> {
        selection::project_directory(&self.anchor)?;
        if switch::archive_id(&self.anchor, false)? != self.identity {
            return fail("SAVE_DESTINATION_CHANGED");
        }
        Ok(())
    }
}

impl Profile {
    /// Return only relative sources and outcomes. Never open backup destinations.
    pub fn save_summary(&self) -> Result<Value> {
        selection::project_directory(&self.state)?;
        check_cutover(&self.state)?;
        let mut rules = Vec::new();
        for rule in &self.saves {
            let path = self.receipt_path(rule)?;
            let status = if path.try_exists()? {
                let receipt: Receipt = serde_json::from_slice(&read(&path)?)
                    .map_err(|_| Error::Sync("INVALID_SAVE_RECEIPT"))?;
                if receipt.complete {
                    "SAVED"
                } else {
                    "INCOMPLETE"
                }
            } else {
                "UNKNOWN"
            };
            let last = self.outcome_path(rule)?;
            let automatic = if last.try_exists()? {
                let result: LastAutomatic = serde_json::from_slice(&read(&last)?)
                    .map_err(|_| Error::Sync("INVALID_SAVE_RECEIPT"))?;
                Some(result)
            } else {
                None
            };
            rules.push(json!({"id":rule.id,"source":rule.source,"status":status,"last_automatic":automatic}));
        }
        Ok(json!({"rules":rules}))
    }

    fn outcome_path(&self, rule: &SaveRule) -> Result<PathBuf> {
        Ok(self
            .state
            .join(format!("automatic-{}.json", digest(&encode(rule)?))))
    }

    fn receipt_path(&self, rule: &SaveRule) -> Result<PathBuf> {
        Ok(self
            .state
            .join(format!("save-{}.json", digest(&encode(rule)?))))
    }

    pub(super) fn rule_destination(&self, rule: &SaveRule) -> Result<(PathBuf, bool)> {
        rule.check_anchor()?;
        self.available_save(&dates::expand(&rule.destination)?)
    }

    pub(super) fn record_copy(&self, rule: &SaveRule, path: &Path, data: &Files) -> Result<()> {
        // A manual run can precede initialization of the sync journal.
        let track = marker(&self.state, "journal.json")?;
        let local = self.receipt_path(rule)?;
        let mut receipt = Receipt {
            fingerprint: fingerprint(data)?,
            path: path.to_owned(),
            complete: false,
        };
        if track {
            save(&local, &encode(&receipt)?, true)?;
        }
        rule.check_anchor()?;
        self.write_copy(Path::new(&rule.source), path, data)?;
        if track {
            receipt.complete = true;
            save(&local, &encode(&receipt)?, true)?;
        }
        Ok(())
    }

    // Only read an interrupted copy to recognize a lost acknowledgement.
    // Never use a receipt to choose a write destination.
    fn matches_copy(&self, rule: &SaveRule, path: &Path, data: &Files) -> Result<bool> {
        if !path.starts_with(&rule.anchor)
            || absolute_local(&self.project, path)? != path
            || existing_parent(path)? != path
        {
            return Ok(false);
        }
        let mut expected = std::collections::BTreeMap::<PathBuf, usize>::new();
        expected.insert(path.to_owned(), 0);
        if in_checkout(path)?
            || path
                .canonicalize()?
                .starts_with(self.project.canonicalize()?)
        {
            if read(&path.join(selection::SAVE_MARKER))? != b"MergeSync local save\n" {
                return Ok(false);
            }
            expected.insert(path.to_owned(), 1);
        }
        for (name, bytes) in data {
            let item = path.join(name);
            // Count each directory once in its parent, even for shared prefixes.
            for dir in item.ancestors().skip(1) {
                if let Some(count) = expected.get_mut(dir) {
                    *count += 1;
                    break;
                }
                expected.insert(dir.to_owned(), 1);
            }
            selection::project_directory(item.parent().ok_or(Error::UnsafePath)?)?;
            if read(&item)? != *bytes {
                return Ok(false);
            }
        }
        for (dir, count) in expected {
            if fs::read_dir(dir)?
                .collect::<std::io::Result<Vec<_>>>()?
                .len()
                != count
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn automatic_save(&self, rule: &SaveRule, committed: &Files) -> Result<&'static str> {
        let (_, data) = self.saved_files(Path::new(&rule.source))?;
        let prefix = format!("{}/", rule.source);
        if !committed
            .iter()
            .filter_map(|(name, bytes)| name.strip_prefix(&prefix).map(|p| (p, bytes)))
            .eq(data.iter().map(|(k, v)| (k.as_str(), v)))
        {
            return fail("SOURCE_CHANGED");
        }
        let local = self.receipt_path(rule)?;
        if local.try_exists()? {
            let mut last: Receipt = serde_json::from_slice(&read(&local)?)
                .map_err(|_| Error::Sync("INVALID_SAVE_RECEIPT"))?;
            if last.fingerprint == fingerprint(&data)? {
                if last.complete {
                    return Ok("UNCHANGED");
                }
                rule.check_anchor()?;
                if self.matches_copy(rule, &last.path, &data).unwrap_or(false) {
                    last.complete = true;
                    save(&local, &encode(&last)?, true)?;
                    return Ok("SAVED");
                }
            }
        }
        let (path, _) = self.rule_destination(rule)?;
        self.record_copy(rule, &path, &data)?;
        Ok("SAVED")
    }

    pub(in crate::sync) fn save_after_sync(
        &self,
        repo: &Repository<'_>,
        base: Option<&str>,
    ) -> Vec<SaveOutcome> {
        if self.saves.is_empty() {
            return Vec::new();
        }
        let committed = base.map_or_else(|| Ok(Files::new()), |id| repo.load(id, &self.id));
        self.saves
            .iter()
            .map(|rule| {
                let outcome = match &committed {
                    Ok(data) => self.automatic_save(rule, data),
                    Err(e) => Err(Error::Sync(e.code())),
                };
                let report = SaveOutcome {
                    id: rule.id.clone(),
                    status: outcome.as_ref().copied().unwrap_or("FAILED"),
                    error: outcome.err().map(|e| e.code()),
                };
                // Diagnostic metadata never controls retries or the transfer result.
                let last = LastAutomatic {
                    at: chrono::Utc::now(),
                    status: report.status.into(),
                    error: report.error.map(String::from),
                };
                if let Err(e) = self
                    .outcome_path(rule)
                    .and_then(|path| save(&path, &encode(&last)?, true))
                {
                    eprintln!("MergeSync save outcome {}: {}", rule.id, e.code());
                }
                report
            })
            .collect()
    }
}
