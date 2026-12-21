//! Canonical, complete Markdown snapshots. Sign the compact JSON of the typed
//! payload. A history link hashes the entire canonical signed envelope.
use super::*;
use ed25519_dalek::{Signature, Signer, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const PROTOCOL: &str = "mergesync/exchange/1";
const NOTE_LIMIT: usize = 256 * 1024;
pub(super) const ARTIFACT_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    protocol: String,
    project: String,
    public_key: String,
    pub revision: usize,
    previous: String,
    pub files: Vec<Note>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Note {
    pub path: String,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Signed {
    pub payload: Snapshot,
    signature: String,
}

pub(super) fn digest(bytes: &[u8]) -> String {
    selection::hex_digest(Sha256::new().chain_update(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(&mut result, "{b:02x}").expect("writing to a String cannot fail");
    }
    result
}

pub(crate) fn decode<const N: usize>(value: &str) -> Result<[u8; N]> {
    if value.len() != 2 * N || !value.is_ascii() {
        return Err(INVALID);
    }
    let mut bytes = [0; N];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&value[2 * i..2 * i + 2], 16).map_err(|_| INVALID)?;
    }
    if hex(&bytes) != value {
        return Err(INVALID);
    }
    Ok(bytes)
}

pub(super) fn public_key(key: &SigningKey) -> String {
    hex(key.verifying_key().as_bytes())
}

fn validate_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Result<()> {
    let rules = crate::rules::NameRules::load(None, false)?;
    let mut previous = "";
    let mut entries = BTreeMap::new();
    for (i, path) in paths.enumerate() {
        if i >= 128 || path.len() > 240 {
            return Err(LIMIT);
        }
        if path <= previous || !path.to_ascii_lowercase().ends_with(".md") {
            return Err(Error::UnsafePath);
        }
        previous = path;
        let mut prefix = String::new();
        for part in path.split('/') {
            selection::validate_name(part)?;
            let lower = part.to_ascii_lowercase();
            if rules.sensitive.matches(&lower)
                || lower.split(['.', '-', '_', ' ']).any(|item| {
                    matches!(
                        item,
                        "secret"
                            | "secrets"
                            | "password"
                            | "passwords"
                            | "token"
                            | "tokens"
                            | "credential"
                            | "credentials"
                    )
                })
            {
                return Err(Error::SensitiveFile);
            }
            if rules.excluded.matches(&lower)
                || (part.starts_with('.') && !matches!(part, ".Plan" | ".serena"))
                || part.starts_with(' ')
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._- ".contains(&c))
            {
                return Err(Error::UnsafePath);
            }
            prefix.push_str(part);
            let is_file = prefix == path;
            if let Some((spelling, file)) =
                entries.insert(prefix.to_ascii_lowercase(), (part, is_file))
                && (spelling != part || file || is_file)
            {
                return Err(Error::UnsafePath);
            }
            prefix.push('/');
        }
    }
    if previous.is_empty() {
        return Err(Error::UnsafePath);
    }
    Ok(())
}

fn validate_text(text: &str) -> Result<()> {
    if text.len() > NOTE_LIMIT {
        return Err(LIMIT);
    }
    if text.contains('\0') || selection::contains_private_key_marker(text.as_bytes()) {
        return Err(Error::SensitiveFile);
    }
    Ok(())
}

impl Snapshot {
    pub fn collect(config: &Config, source: &Source) -> Result<Self> {
        validate_paths(source.paths.iter().map(String::as_str))?;
        let mut files = Vec::new();
        let mut total = 0;
        for path in &source.paths {
            let file = source.root.join(path);
            root(file.parent().ok_or(Error::UnsafePath)?)?;
            let bytes = read(&file, NOTE_LIMIT)?;
            total += bytes.len();
            if total > ARTIFACT_LIMIT {
                return Err(LIMIT);
            }
            let text = String::from_utf8(bytes).map_err(|_| Error::UnsafePath)?;
            validate_text(&text)?;
            files.push(Note {
                path: path.clone(),
                text,
            });
        }
        let snapshot = Self {
            protocol: PROTOCOL.into(),
            project: config.project.clone(),
            public_key: config.public_key.clone(),
            revision: config.revision + 1,
            previous: config.head.clone(),
            files,
        };
        if encode(&snapshot)?.len() + 155 > ARTIFACT_LIMIT {
            return Err(LIMIT);
        }
        Ok(snapshot)
    }

    pub fn review(&self) -> Result<String> {
        Ok(digest(&encode(self)?))
    }

    pub fn preview(&self, pending: bool) -> Result<Value> {
        let files:Vec<_> = self.files.iter().map(|file| json!({"path":file.path,"sha256":digest(file.text.as_bytes()),"bytes":file.text.len()})).collect();
        Ok(
            json!({"project":self.project,"public_key":self.public_key,"review":self.review()?,"revision":self.revision,"files":files,"pending":pending}),
        )
    }

    pub fn sign(self, key: &SigningKey) -> Result<Signed> {
        if public_key(key) != self.public_key {
            return Err(MISMATCH);
        }
        let signature = hex(&key.sign(&encode(&self)?).to_bytes());
        Ok(Signed {
            payload: self,
            signature,
        })
    }
}

impl Signed {
    pub fn verify(&self, config: &Config, revision: usize, previous: &str) -> Result<()> {
        let p = &self.payload;
        if p.public_key != config.public_key || p.project != config.project {
            return Err(MISMATCH);
        }
        if p.protocol != PROTOCOL || p.revision != revision || p.previous != previous {
            return Err(INVALID);
        }
        let key = VerifyingKey::from_bytes(&decode(&config.public_key)?).map_err(|_| INVALID)?;
        let signature = Signature::from_bytes(&decode(&self.signature)?);
        key.verify_strict(&encode(p)?, &signature)
            .map_err(|_| INVALID)?;
        validate_paths(p.files.iter().map(|note| note.path.as_str()))?;
        for note in &p.files {
            validate_text(&note.text)?;
        }
        Ok(())
    }
}
