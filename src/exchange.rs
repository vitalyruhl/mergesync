//! Experimental one-way exchange. Private state and a read-only transport
//! for recipients are separate from ordinary synchronization profiles.
pub mod routes;
pub(crate) mod snapshot;
mod storage;

use crate::{Error, selection};
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use snapshot::{ARTIFACT_LIMIT, Signed, Snapshot, digest, public_key};
use std::fs;
use std::path::{Path, PathBuf};
use storage::*;

type Result<T> = std::result::Result<T, Error>;
const INVALID: Error = Error::Sync("EXCHANGE_INVALID_HISTORY");
const LIMIT: Error = Error::Sync("EXCHANGE_LIMIT");
const MISMATCH: Error = Error::Sync("EXCHANGE_TRUST_MISMATCH");
const STALE: Error = Error::Sync("EXCHANGE_STALE_REVIEW");
const USAGE: Error = Error::Sync("EXCHANGE_ARGUMENTS");
const ROLLBACK: Error = Error::Sync("EXCHANGE_ROLLBACK");
const HISTORY_LIMIT: usize = 64 * 1024 * 1024;
const MAX_REVISIONS: usize = 256;

// Ordinary synchronization uses a distinct key directory and signing domain.
pub(crate) fn new_device_key(state: &Path) -> Result<String> {
    let mut seed = zeroize::Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *seed).map_err(|_| Error::Sync("SIGNING_RANDOM"))?;
    let key = public_key(&SigningKey::from_bytes(&seed));
    let parent = state.join("signing");
    if !parent.try_exists()? {
        fs::create_dir(&parent)?;
    }
    let dir = fresh(&root(&parent)?.join(&key))?;
    create_private_file(&dir, "publisher.key", &*seed)?;
    Ok(key)
}

pub(crate) fn create_private_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let tmp = stage(dir)?;
    #[cfg(windows)]
    crate::sync::approval::private_exchange_state(tmp.path())?;
    save(&tmp.path().join(name), bytes, false)?;
    install(tmp, dir)
}

pub(crate) fn private_file(dir: &Path, name: &str) -> Result<fs::File> {
    let dir = root(dir)?;
    private(&dir.metadata()?)?;
    let file = selection::open_single_file(&dir.join(name))?;
    private(&file.metadata()?)?;
    Ok(file)
}

pub(crate) fn device_key(state: &Path, key: &str) -> Result<SigningKey> {
    load_device_key(state, key).map_err(|error| error.setup("read", "signing_key"))
}

fn load_device_key(state: &Path, key: &str) -> Result<SigningKey> {
    let dir = root(&state.join("signing").join(key))?;
    private(&dir.metadata()?)?;
    let secret = signing_key(&dir)?;
    if public_key(&secret) != key {
        return Err(Error::Sync("SIGNING_KEY_MISMATCH"));
    }
    Ok(secret)
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| INVALID)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    root: PathBuf,
    paths: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    project: String,
    exchange: PathBuf,
    public_key: String,
    source: Option<Source>,
    revision: usize,
    head: String,
    // Preserve the exact approved snapshot across a crash during publication.
    pending: Option<Signed>,
}

struct History {
    latest: Option<Snapshot>,
    bytes: usize,
    head: String,
}

fn filename(revision: usize) -> String {
    format!("{revision:08}.json")
}

impl Config {
    fn check(&self, state: &Path) -> Result<()> {
        root(&self.exchange)?;
        separate(state, &self.exchange)?;
        if let Some(source) = &self.source {
            root(&source.root)?;
            separate(state, &source.root)?;
            separate(&self.exchange, &source.root)?;
        }
        if self.project.is_empty()
            || self.project.len() > 96
            || !self
                .project
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(USAGE);
        }
        Ok(())
    }

    fn status(&self) -> Value {
        json!({"project":self.project,"public_key":self.public_key,"revision":self.revision,"head":self.head})
    }

    fn checkpoint(&self, state: &Path) -> Result<()> {
        save(&state.join("state.json"), &encode(self)?, true)
    }

    fn history(&self) -> Result<History> {
        self.inspect_history(|_| Ok(()))
    }

    fn inspect_history(&self, mut inspect: impl FnMut(&Snapshot) -> Result<()>) -> Result<History> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.exchange)? {
            if names.len() >= MAX_REVISIONS {
                return Err(LIMIT);
            }
            names.push(entry?.file_name());
        }
        names.sort();
        if names.len() < self.revision {
            return Err(ROLLBACK);
        }
        let mut history = History {
            latest: None,
            bytes: 0,
            head: String::new(),
        };
        for (index, name) in names.into_iter().enumerate() {
            let revision = index + 1;
            if name.to_str() != Some(&filename(revision)) {
                return Err(INVALID);
            }
            let bytes = read(&self.exchange.join(name), ARTIFACT_LIMIT)?;
            history.bytes += bytes.len();
            if history.bytes > HISTORY_LIMIT {
                return Err(LIMIT);
            }
            let signed: Signed = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
            if encode(&signed)? != bytes {
                return Err(INVALID);
            }
            signed.verify(self, revision, &history.head)?;
            history.head = digest(&bytes);
            if revision == self.revision && history.head != self.head {
                return Err(ROLLBACK);
            }
            // The one publisher can only have advanced by its pending write.
            if self.source.is_some()
                && revision > self.revision
                && (revision != self.revision + 1
                    || bytes != encode(self.pending.as_ref().ok_or(INVALID)?)?)
            {
                return Err(INVALID);
            }
            inspect(&signed.payload)?;
            history.latest = Some(signed.payload);
        }
        Ok(history)
    }

    fn advance(&mut self, history: &History) -> Result<()> {
        self.revision = history.latest.as_ref().ok_or(INVALID)?.revision;
        self.head.clone_from(&history.head);
        self.pending = None;
        Ok(())
    }

    fn publish(&mut self, state: &Path, expect: Option<&str>) -> Result<Value> {
        let source = self.source.as_ref().ok_or(USAGE)?;
        let history = self.history()?;
        if history
            .latest
            .as_ref()
            .is_some_and(|p| p.revision > self.revision)
        {
            self.advance(&history)?;
            self.checkpoint(state)?;
            return self.publish(state, expect);
        }
        if let (Some(review), Some(last)) = (expect, history.latest)
            && last.review()? == review
            && self.pending.is_none()
        {
            return Ok(self.status());
        }
        if self.revision >= MAX_REVISIONS {
            return Err(LIMIT);
        }
        if let Some(pending) = &self.pending {
            pending.verify(self, self.revision + 1, &self.head)?;
            let Some(token) = expect else {
                return pending.payload.preview(true);
            };
            if token != pending.payload.review()? {
                return Err(STALE);
            }
        } else {
            let snapshot = Snapshot::collect(self, source)?;
            let Some(token) = expect else {
                return snapshot.preview(false);
            };
            if token != snapshot.review()? {
                return Err(STALE);
            }
            self.pending = Some(snapshot.sign(&signing_key(state)?)?);
        }
        let artifact = encode(self.pending.as_ref().ok_or(INVALID)?)?;
        if artifact.len() > ARTIFACT_LIMIT || artifact.len() + history.bytes > HISTORY_LIMIT {
            return Err(LIMIT);
        }
        self.checkpoint(state)?;
        save(
            &self.exchange.join(filename(self.revision + 1)),
            &artifact,
            false,
        )?;
        let published = self.history()?;
        if published.head != digest(&artifact) {
            return Err(INVALID);
        }
        self.advance(&published)?;
        self.checkpoint(state)?;
        Ok(self.status())
    }
}

fn receive(snapshot: &Snapshot, target: &Path) -> Result<()> {
    let output = stage(target)?;
    for note in &snapshot.files {
        let file = output.path().join(&note.path);
        let parent = file.parent().ok_or(Error::UnsafePath)?;
        fs::create_dir_all(parent)?;
        root(parent)?;
        save(&file, note.text.as_bytes(), false)?;
    }
    install(output, target)
}

struct Options<'a>(&'a [[String; 2]]);

impl<'a> Options<'a> {
    fn get(&self, flag: &str) -> Result<&'a str> {
        self.0
            .iter()
            .find(|p| p[0] == flag)
            .map(|p| p[1].as_str())
            .ok_or(USAGE)
    }

    fn parse(operation: &str, args: &'a [String]) -> Result<Self> {
        let allowed: &[&str] = match operation {
            "init" => &["--source", "--project", "--exchange", "--file"],
            "trust" => &["--project", "--exchange", "--public-key", "--head"],
            "publish" => &["--expect"],
            "receive" => &["--to"],
            "verify" | "preview" => &[],
            _ => return Err(USAGE),
        };
        let mut flags = std::collections::BTreeSet::new();
        let (pairs, remainder) = args.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(USAGE);
        }
        for pair in pairs {
            let name = pair[0].as_str();
            if (name != "--state" && !allowed.contains(&name))
                || (!flags.insert(name) && name != "--file")
                || pair[1].is_empty()
            {
                return Err(USAGE);
            }
        }
        if flags.len() != allowed.len() + 1 {
            return Err(USAGE);
        }
        Ok(Self(pairs))
    }

    fn create(&self, state: &Path, publisher: bool) -> Result<Value> {
        let mut config = Config {
            project: self.get("--project")?.into(),
            exchange: root(Path::new(self.get("--exchange")?))?,
            public_key: String::new(),
            source: None,
            revision: 0,
            head: String::new(),
            pending: None,
        };
        if publisher {
            let mut paths: Vec<String> = self
                .0
                .iter()
                .filter(|p| p[0] == "--file")
                .map(|p| p[1].clone())
                .collect();
            paths.sort();
            config.source = Some(Source {
                root: root(Path::new(self.get("--source")?))?,
                paths,
            });
        }
        config.check(state)?;
        let stage = stage(state)?;
        #[cfg(windows)]
        crate::sync::approval::private_exchange_state(stage.path())?;
        if let Some(source) = &config.source {
            if fs::read_dir(&config.exchange)?.next().is_some() {
                return Err(Error::Sync("EXCHANGE_NOT_EMPTY"));
            }
            let mut seed = zeroize::Zeroizing::new([0u8; 32]);
            getrandom::fill(&mut *seed).map_err(|_| Error::Sync("EXCHANGE_RANDOM"))?;
            config.public_key = public_key(&SigningKey::from_bytes(&seed));
            Snapshot::collect(&config, source)?;
            save(&stage.path().join("publisher.key"), &*seed, false)?;
        } else {
            config.public_key = self.get("--public-key")?.into();
            let history = config.history()?;
            if history.head != self.get("--head")? {
                return Err(MISMATCH);
            }
            config.advance(&history)?;
        }
        save(&stage.path().join("client.lock"), b"", false)?;
        config.checkpoint(stage.path())?;
        install(stage, state)?;
        Ok(config.status())
    }
}

// On Unix a concurrent fork can retain an open file description until exec.
// Release the lock at operation end, even when another handle survives.
struct ExchangeLock(fs::File);

impl ExchangeLock {
    fn acquire(state: &Path) -> Result<Self> {
        let file = selection::open_single_file(&state.join("client.lock"))?;
        file.try_lock().map_err(|_| Error::Sync("CLIENT_BUSY"))?;
        Ok(Self(file))
    }
}

impl Drop for ExchangeLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Run one CLI operation. No shared metadata can supply local trust or paths.
pub fn run(args: &[String]) -> Result<Value> {
    let (operation, rest) = args.split_first().ok_or(USAGE)?;
    let options = Options::parse(operation, rest)?;
    let state = Path::new(options.get("--state")?);
    if matches!(operation.as_str(), "init" | "trust") {
        return options.create(&fresh(state)?, operation == "init");
    }
    let state = root(state)?;
    private(&state.metadata()?)?;
    let _lock = ExchangeLock::acquire(&state)?;
    let mut config: Config = serde_json::from_slice(&read(
        &state.join("state.json"),
        ARTIFACT_LIMIT + 128 * 1024,
    )?)
    .map_err(|_| Error::Sync("EXCHANGE_STATE"))?;
    config.check(&state)?;
    match operation.as_str() {
        "preview" => config.publish(&state, None),
        "publish" => config.publish(&state, Some(options.get("--expect")?)),
        "verify" | "receive" => {
            let history = config.history()?;
            if config.source.is_some()
                && (operation == "receive"
                    || config.pending.is_some() && history.head == config.head)
            {
                return Err(USAGE);
            }
            config.advance(&history)?;
            config.checkpoint(&state)?;
            if operation == "receive" {
                let target = fresh(Path::new(options.get("--to")?))?;
                separate(&state, &target)?;
                separate(&config.exchange, &target)?;
                receive(&history.latest.ok_or(INVALID)?, &target)?;
            }
            Ok(config.status())
        }
        _ => Err(USAGE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample() -> (tempfile::TempDir, Config, SigningKey) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("notes");
        let exchange = tmp.path().join("shared");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&exchange).unwrap();
        fs::write(root.join("one.md"), "approved").unwrap();
        let key = SigningKey::from_bytes(&[11; 32]);
        let config = Config {
            source: Some(Source {
                root,
                paths: vec!["one.md".into()],
            }),
            public_key: public_key(&key),
            project: "sample".into(),
            exchange,
            revision: 0,
            head: String::new(),
            pending: None,
        };
        (tmp, config, key)
    }

    #[test]
    fn nested_state_or_transport_rejected_before_creation() {
        let (tmp, mut config, _key) = sample();
        let source = config.source.as_ref().unwrap().root.clone();
        let nested = source.join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        let inside = fresh(&nested.join("state")).unwrap();
        assert_eq!(config.check(&inside).unwrap_err().code(), "UNSAFE_PATH");
        assert!(!inside.exists());
        let sibling = fresh(&tmp.path().join("notes-private")).unwrap();
        config.check(&sibling).unwrap();
        config.exchange = nested;
        assert_eq!(config.check(&sibling).unwrap_err().code(), "UNSAFE_PATH");
        assert!(!sibling.exists());
    }

    #[test]
    fn rejected_even_with_valid_signatures() {
        let (_tmp, config, key) = sample();
        for path in [
            "../escape.md",
            "link\\escape.md",
            "CON.md",
            "bad:stream.md",
            ".env.md",
            "Secrets.md",
            "raw.txt",
            "ONE.md",
            "one.md",
            "one.md/child.md",
        ] {
            let mut p = Snapshot::collect(&config, config.source.as_ref().unwrap()).unwrap();
            p.files.push(snapshot::Note {
                path: path.into(),
                text: String::new(),
            });
            p.files.sort_by(|a, b| a.path.cmp(&b.path));
            let signed = p.sign(&key).unwrap();
            assert!(signed.verify(&config, 1, "").is_err(), "{path}");
        }
    }

    #[test]
    fn pinned_reader_refuses_valid_alternate_branch() {
        let (_tmp, mut config, key) = sample();
        let path = config.exchange.join(filename(1));
        let p = Snapshot::collect(&config, config.source.as_ref().unwrap()).unwrap();
        config.source = None;
        let mut other: Snapshot = serde_json::from_slice(&encode(&p).unwrap()).unwrap();
        other.files[0].text = "other".into();
        let first = encode(&p.sign(&key).unwrap()).unwrap();
        fs::write(&path, &first).unwrap();
        config.advance(&config.history().unwrap()).unwrap();
        fs::write(&path, encode(&other.sign(&key).unwrap()).unwrap()).unwrap();
        assert_eq!(config.history().err().unwrap().code(), "EXCHANGE_ROLLBACK");
        fs::write(&path, &first).unwrap();
        assert_eq!(config.history().unwrap().head, digest(&first));
    }

    #[test]
    fn resume_before_and_after_install_never_signs_a_second_snapshot() {
        for installed in [false, true] {
            let (tmp, mut config, key) = sample();
            let source = config.source.as_ref().unwrap();
            let p = Snapshot::collect(&config, source).unwrap();
            let review = p.review().unwrap();
            config.pending = Some(p.sign(&key).unwrap());
            let bytes = encode(config.pending.as_ref().unwrap()).unwrap();
            fs::write(source.root.join("one.md"), "not approved").unwrap();
            let state = tmp.path().join("private");
            fs::create_dir(&state).unwrap();
            config.checkpoint(&state).unwrap();
            if installed {
                fs::write(config.exchange.join(filename(1)), &bytes).unwrap();
            } else {
                assert_eq!(config.publish(&state, None).unwrap()["pending"], true);
                assert!(config.publish(&state, Some("incorrect")).is_err());
            }
            for _ in 0..2 {
                let report = config.publish(&state, Some(&review)).unwrap();
                assert_eq!(report["revision"], 1);
                assert_eq!(report["head"], digest(&bytes));
            }
            assert_eq!(fs::read_dir(&config.exchange).unwrap().count(), 1);
            assert_eq!(fs::read(config.exchange.join(filename(1))).unwrap(), bytes);
        }
    }

    #[test]
    fn stale_review_does_not_publish() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("notes");
        let transport = tmp.path().join("exchange");
        let state = tmp.path().join("state");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&transport).unwrap();
        fs::write(source.join("one.md"), "first").unwrap();
        fs::write(source.join("private.md"), "unrelated").unwrap();
        let mut args = vec![
            "init".to_owned(),
            "--state".into(),
            state.display().to_string(),
        ];
        args.extend(
            [
                "--source",
                source.to_str().unwrap(),
                "--exchange",
                transport.to_str().unwrap(),
                "--project",
                "test",
                "--file",
                "one.md",
            ]
            .map(str::to_owned),
        );
        run(&args).unwrap();
        args.truncate(3);
        args[0] = "preview".into();
        let result = run(&args).unwrap();
        assert!(!result.to_string().contains("first"));
        assert!(!result.to_string().contains("private.md"));
        args[0] = "publish".into();
        args.extend(["--expect".into(), result["review"].as_str().unwrap().into()]);
        fs::write(source.join("one.md"), "changed").unwrap();
        assert_eq!(run(&args).unwrap_err().code(), "EXCHANGE_STALE_REVIEW");
        assert!(fs::read_dir(transport).unwrap().next().is_none());
        assert_eq!(
            fs::read_to_string(source.join("private.md")).unwrap(),
            "unrelated"
        );
    }
}
