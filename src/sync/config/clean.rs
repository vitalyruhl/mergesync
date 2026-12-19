//! Offline review of an existing selection. Never follow a link from document text.
use super::{Profile, Result, fail};
use crate::{Selection, selection, sync::digest};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

#[derive(Clone, Copy, Serialize)]
struct Site<'a> {
    path: &'a str,
    line: usize,
}

#[derive(Default)]
struct Report<'a> {
    entries: Vec<Value>,
    bytes: usize,
    truncated: bool,
    tasks: BTreeMap<String, Site<'a>>,
    facts: BTreeMap<(String, String), (String, Site<'a>)>,
}

impl<'a> Report<'a> {
    fn flag(&mut self, kind: &str, site: Site, related: Option<Site>) {
        if self.truncated {
            return;
        }
        let entry = json!({"kind":kind,"source":site,"related":related});
        self.bytes += entry.to_string().len();
        if self.entries.len() >= 100 || self.bytes > 18 * 1024 {
            self.truncated = true;
        } else {
            self.entries.push(entry);
        }
    }

    fn markdown(&mut self, file: &'a str, text: &str, paths: &BTreeSet<&str>) {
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
            if let Some((checked, task)) = ["- [x] ", "- [X] ", "- [ ] "]
                .into_iter()
                .find_map(|p| line.strip_prefix(p).map(|t| (p != "- [ ] ", t)))
            {
                if checked {
                    self.flag("task_completed", site, None);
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
                let Some((target, _)) = link.split_once(')') else {
                    continue;
                };
                let target = target.split('#').next().unwrap_or("");
                if !target.ends_with(".md")
                    || target.starts_with('/')
                    || target.contains([':', '\\', '?', '%', ' '])
                {
                    continue;
                }
                let mut parts: Vec<_> = file.split('/').collect();
                parts.pop();
                let mut inside = true;
                for part in target.split('/') {
                    match part {
                        "." | "" => {}
                        ".." => {
                            if parts.pop().is_none() {
                                inside = false;
                                break;
                            }
                        }
                        _ => parts.push(part),
                    }
                }
                if inside && !paths.contains(parts.join("/").as_str()) {
                    self.flag("reference_unresolved", site, None);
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
        let selected = self.selected_status()?;
        if selected.selection != Selection::Ready {
            return fail("SELECTION_REQUIRED");
        }
        let mut report = Report::default();
        let paths: BTreeSet<_> = selected.files.iter().map(|f| f.path.as_str()).collect();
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
                report.markdown(&f.path, text, &paths);
            } else {
                skipped += 1;
            }
        }
        let mut result = json!({"schema_version":1,"review_only":true,"selected":selected.files.len(),
            "skipped_markdown":skipped,"truncated":report.truncated,"findings":report.entries});
        if preview {
            result["fingerprint"] = json!(selected.fingerprint());
            result["proposed_deletions"] = json!([]);
        }
        Ok(result)
    }
}
