//! Offline review of an existing selection. Never follow a link from document text.
#[path = "coverage.rs"]
mod coverage;
use super::{Profile, Result, fail};
use crate::{
    Selection,
    selection::{self, Inventory, Reference},
    sync::digest,
};
use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io::Read};

#[derive(Clone, Copy, Serialize)]
struct Site<'a> {
    path: &'a str,
    line: usize,
}

#[derive(Default, Serialize)]
struct References {
    selected: usize,
    outside_selection: usize,
    missing: usize,
    unverifiable: usize,
}

#[derive(Default, Serialize)]
struct Completed {
    by_date: BTreeMap<NaiveDate, usize>,
    undated: usize,
}

// A date mentioned on the task line is a grouping hint, never a proof of
// completion time. Keep invalid dates, ranges and ambiguous lines separate.
fn task_date(task: &str) -> Option<NaiveDate> {
    let mut tokens = task
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|s| s.len() == 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-');
    let date = tokens.next()?.parse().ok()?;
    tokens.next().is_none().then_some(date)
}

// Surface review locations only. A product version in a document might refer
// to another project, a past release or an intentionally pinned installation.
fn claim(line: &str) -> Option<&'static str> {
    let line = line.to_ascii_lowercase();
    let current = line
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "current" | "currently" | "latest" | "installed" | "running" | "version"
            )
        });
    if current
        && line
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
            .any(|word| {
                let token = word.trim_end_matches('.');
                let mut parts = token.strip_prefix('v').unwrap_or(token).split('.');
                let first = parts.next().unwrap_or("");
                let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
                (first == "dev" || number(first))
                    && parts.next().is_some_and(number)
                    && parts.all(number)
            })
    {
        return Some("stale_version_candidate");
    }
    [
        "no release",
        "not released",
        "not yet released",
        "unreleased",
        "no rollout",
        "no vm rollout",
        "not rolled out",
        "no deployment",
        "not deployed",
    ]
    .iter()
    .any(|phrase| line.contains(phrase))
    .then_some("stale_status_candidate")
}

#[derive(Default)]
struct Report<'a> {
    entries: Vec<Value>,
    bytes: usize,
    truncated: bool,
    references: References,
    completed: Completed,
    tasks: BTreeMap<String, Site<'a>>,
    facts: BTreeMap<(String, String), (String, Site<'a>)>,
}

impl<'a> Report<'a> {
    fn flag(&mut self, kind: &str, site: Site, related: Option<Site>) -> bool {
        self.add(json!({"kind":kind,"source":site,"related":related}))
    }

    fn add(&mut self, entry: Value) -> bool {
        if self.truncated {
            return false;
        }
        self.bytes += entry.to_string().len();
        if self.entries.len() >= 100 || self.bytes > 18 * 1024 {
            self.truncated = true;
        } else {
            self.entries.push(entry);
        }
        !self.truncated
    }

    fn markdown(&mut self, file: &'a str, text: &str, inventory: &Inventory) {
        self.front_matter(file, text);
        let mut fence = None;
        for (i, line) in text.lines().enumerate() {
            if self.truncated {
                break;
            }
            let line = line.trim_start();
            if let Some(marker) = ["```", "~~~"].into_iter().find(|m| line.starts_with(m)) {
                if fence.is_none() {
                    fence = Some(marker);
                } else if fence == Some(marker) {
                    fence = None;
                }
                continue;
            }
            if fence.is_some() {
                continue;
            }
            let site = Site {
                path: file,
                line: i + 1,
            };
            if let Some(kind) = claim(line) {
                self.flag(kind, site, None);
            }
            if let Some((checked, task)) = ["- [x] ", "- [X] ", "- [ ] "]
                .into_iter()
                .find_map(|p| line.strip_prefix(p).map(|t| (p != "- [ ] ", t)))
            {
                if checked {
                    let date = task_date(task);
                    if !self.add(
                        json!({"kind":"task_completed","source":site,"related":null,"date":date}),
                    ) {
                        break;
                    }
                    if let Some(date) = date {
                        *self.completed.by_date.entry(date).or_default() += 1;
                    } else {
                        self.completed.undated += 1;
                    }
                }
                let id = task
                    .trim_start_matches('*')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_end_matches(['*', ':']);
                if id.len() <= 40
                    && id.starts_with(|c: char| c.is_ascii_uppercase())
                    && id.bytes().any(|b| b.is_ascii_digit())
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                {
                    if let Some(other) = self.tasks.get(id).copied() {
                        self.flag("task_repeated", site, Some(other));
                    } else {
                        self.tasks.insert(id.into(), site);
                    }
                }
            }
            for link in line.split("](").skip(1) {
                if self.truncated {
                    break;
                }
                let Some((target, _)) = link.split_once(')') else {
                    continue;
                };
                let target = target.split('#').next().unwrap_or("");
                if !target.ends_with(".md") || target.contains("://") {
                    continue;
                }
                match inventory.reference(file, target) {
                    Reference::Selected => self.references.selected += 1,
                    Reference::OutsideSelection => {
                        if self.flag("reference_outside_selection", site, None) {
                            self.references.outside_selection += 1;
                        }
                    }
                    Reference::Missing => {
                        if self.flag("reference_unresolved", site, None) {
                            self.references.missing += 1;
                        }
                    }
                    Reference::Unverifiable => {
                        if self.flag("reference_unverifiable", site, None) {
                            self.references.unverifiable += 1;
                        }
                    }
                }
            }
        }
    }

    // Only compare simple, explicitly scoped front matter. Do not interpret prose or YAML.
    fn front_matter(&mut self, file: &'a str, text: &str) {
        let mut lines = text.lines();
        if lines.next() != Some("---") {
            return;
        }
        let mut fields = BTreeMap::new();
        for n in 2..=64 {
            let Some(line) = lines.next() else { return };
            if line == "---" {
                if !fields.contains_key("scope") {
                    return;
                }
                let context = ["scope", "identity", "version", "period"];
                let scope = digest(
                    &serde_json::to_vec(&context.map(|k| fields.get(k).map(|(v, _)| v)))
                        .expect("strings"),
                );
                for (key, (value, line)) in fields {
                    if context.contains(&key) {
                        continue;
                    }
                    let site = Site { path: file, line };
                    let index = (scope.clone(), key.to_string());
                    let value = digest(str::as_bytes(value));
                    if let Some((previous, other)) = self.facts.get(&index) {
                        if *previous != value {
                            self.flag("fact_conflict", site, Some(*other));
                        }
                    } else {
                        self.facts.insert(index, (value, site));
                    }
                }
                return;
            }
            let Some((key, value)) = line.split_once(": ") else {
                return;
            };
            if key.is_empty()
                || key.len() > 64
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                || value.trim().is_empty()
                || value.len() > 512
                || fields.insert(key, (value.trim(), n)).is_some()
            {
                return;
            }
        }
    }
}

impl Profile {
    pub fn clean_report(&self, preview: bool) -> Result<Value> {
        let (selected, inventory, coverage) = self.review_selection()?;
        if selected.selection != Selection::Ready {
            return fail("SELECTION_REQUIRED");
        }
        let mut report = Report::default();
        let mut hashes = BTreeMap::new();
        let mut skipped = 0;
        let mut budget = 16 * 1024 * 1024;
        for f in &selected.files {
            if report.truncated {
                break;
            }
            let site = Site {
                path: &f.path,
                line: 1,
            };
            if f.sha256 == digest(b"") {
                report.flag("empty", site, None);
                continue;
            }
            if let Some(other) = hashes.get(&f.sha256) {
                report.flag("duplicate", site, Some(*other));
            } else {
                hashes.insert(&f.sha256, site);
            }
            if !f.path.ends_with(".md") {
                continue;
            }
            let file = selection::open_single_file(&self.project.join(&f.path))?;
            let limit = budget.min(1024 * 1024);
            if file.metadata()?.len() > limit {
                skipped += 1;
                continue;
            }
            let mut bytes = Vec::new();
            file.take(limit + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > limit || digest(&bytes) != f.sha256 {
                return fail("SOURCE_CHANGED");
            }
            budget -= bytes.len() as u64;
            if let Ok(text) = std::str::from_utf8(&bytes) {
                report.markdown(&f.path, text, &inventory);
            } else {
                skipped += 1;
            }
        }
        let mut result = json!({"schema_version":1,"review_only":true,"selected":selected.files.len(),
            "skipped_markdown":skipped,"truncated":report.truncated || inventory.truncated,
            "coverage":coverage,"references":report.references,
            "completed_tasks":report.completed,"findings":report.entries});
        if preview {
            result["fingerprint"] = json!(selected.fingerprint());
            result["proposed_deletions"] = json!([]);
        }
        Ok(result)
    }
}
