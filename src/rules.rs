use crate::Error;
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct NameRules {
    pub excluded: Patterns,
    pub sensitive: Patterns,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Patterns {
    names: Vec<String>,
    prefixes: Vec<String>,
    suffixes: Vec<String>,
}

impl NameRules {
    pub fn load(extra: Option<&str>, nested: bool) -> Result<Self, Error> {
        let mut rules = Self::parse(include_str!("../config/selection.json"))?;
        // Only relax the bundled rule. Additional local exclusions always win.
        if nested {
            rules.excluded.names.retain(|name| name != ".syncignore");
        }
        if let Some(json) = extra {
            let additional = Self::parse(json)?;
            rules.excluded.extend(additional.excluded);
            rules.sensitive.extend(additional.sensitive);
        }
        Ok(rules)
    }

    fn parse(json: &str) -> Result<Self, Error> {
        let mut rules: Self = serde_json::from_str(json).map_err(|_| Error::InvalidPolicy)?;
        for set in [&mut rules.excluded, &mut rules.sensitive] {
            for item in set
                .names
                .iter_mut()
                .chain(&mut set.prefixes)
                .chain(&mut set.suffixes)
            {
                if item.trim().is_empty()
                    || item.contains(['/', '\\', '*', '?'])
                    || item.chars().any(char::is_control)
                {
                    return Err(Error::InvalidPolicy);
                }
                *item = item.to_lowercase();
            }
        }
        Ok(rules)
    }
}

impl Patterns {
    fn extend(&mut self, other: Self) {
        self.names.extend(other.names);
        self.prefixes.extend(other.prefixes);
        self.suffixes.extend(other.suffixes);
    }

    pub fn matches(&self, lowercase: &str) -> bool {
        self.names.iter().any(|name| name == lowercase)
            || self
                .prefixes
                .iter()
                .any(|prefix| lowercase.starts_with(prefix))
            || self
                .suffixes
                .iter()
                .any(|suffix| lowercase.ends_with(suffix))
    }
}
