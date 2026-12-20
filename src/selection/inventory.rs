//! Optional, bounded index of regular entries encountered during selection.
//! Only counters leave this module. A link can query this index, never the disk.
use super::{NameRules, validate_name};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Inventory {
    pub unlisted: usize,
    pub directories: usize,
    pub filtered: usize,
    pub truncated: bool,
    pub(super) filters: NameRules,
    bytes: usize,
    entries: BTreeMap<String, (String, Entry)>,
}

pub(super) enum Entry {
    Directory,
    Selected,
    Unlisted,
}

pub(crate) enum Reference {
    Selected,
    OutsideSelection,
    Missing,
    Unverifiable,
}

impl Inventory {
    pub(super) fn record(&mut self, path: &str, entry: Entry) {
        if self.truncated {
            return;
        }
        let folded = path.to_lowercase();
        self.bytes += path.len() + folded.len();
        if self.entries.len() >= 10_000 || self.bytes > 2 * 1024 * 1024 {
            self.truncated = true;
            return;
        }
        self.entries.insert(folded, (path.to_owned(), entry));
    }

    pub(crate) fn reference(&self, source: &str, target: &str) -> Reference {
        if source.len() + target.len() > 4096
            || target.starts_with('/')
            || target.contains([':', '\\', '?', '%', ' '])
        {
            return Reference::Unverifiable;
        }
        let mut parts: Vec<_> = source.split('/').collect();
        parts.pop();
        for part in target.split('/') {
            match part {
                "." => {}
                ".." => {
                    if parts.pop().is_none() {
                        return Reference::Unverifiable;
                    }
                }
                name if validate_name(name).is_err() => return Reference::Unverifiable,
                name => parts.push(name),
            }
        }
        let Some((name, parent)) = parts.split_last() else {
            return Reference::Unverifiable;
        };
        let lower = name.to_lowercase();
        if self.filters.excluded.matches(&lower) || self.filters.sensitive.matches(&lower) {
            return Reference::Unverifiable;
        }
        let path = parts.join("/");
        if let Some((actual, entry)) = self.entries.get(&path.to_lowercase()) {
            if actual != &path {
                return Reference::Unverifiable;
            }
            return match entry {
                Entry::Selected => Reference::Selected,
                Entry::Unlisted => Reference::OutsideSelection,
                Entry::Directory => Reference::Unverifiable,
            };
        }
        // An absent entry proves absence only in a fully inspected parent.
        // This also keeps external roots and ignored subtrees opaque.
        let parent = parent.join("/");
        if !self.truncated
            && let Some((actual, Entry::Directory)) = self.entries.get(&parent.to_lowercase())
            && actual == &parent
        {
            return Reference::Missing;
        }
        Reference::Unverifiable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_index_never_turns_a_skipped_entry_into_a_broken_link() {
        let mut inventory = Inventory::default();
        inventory.record("notes", Entry::Directory);
        assert!(matches!(
            inventory.reference("notes/index.md", "later.md"),
            Reference::Missing
        ));
        for i in 0..10_100 {
            inventory.record(&format!("notes/{i}.md"), Entry::Unlisted);
        }
        inventory.record("notes/later.md", Entry::Selected);
        assert!(inventory.truncated);
        assert!(matches!(
            inventory.reference("notes/index.md", "later.md"),
            Reference::Unverifiable
        ));
        assert!(matches!(
            inventory.reference("notes/index.md", "0.md"),
            Reference::OutsideSelection
        ));
    }
}
