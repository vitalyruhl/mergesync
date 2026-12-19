//! Fixed, independent exchange endpoints supplied by the local operator.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const BAD: Error = Error::Sync("EXCHANGE_ROUTES");
const CHANGED: Error = Error::Sync("EXCHANGE_ROUTE_CHANGED");
const OCCUPIED: Error = Error::Sync("EXCHANGE_DESTINATION_EXISTS");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    routes: Vec<Route>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Route {
    name: String,
    state: PathBuf,
    #[serde(default, deserialize_with = "target_path")]
    target: Option<PathBuf>,
}

// A missing target means publisher. An explicit null is a configuration error.
fn target_path<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<PathBuf>, D::Error> {
    PathBuf::deserialize(d).map(Some)
}

#[derive(PartialEq, Eq)]
struct Pin {
    route: Route,
    project: String,
    identity: String,
}

impl Pin {
    fn role(&self) -> &'static str {
        if self.route.target.is_some() {
            "reader"
        } else {
            "publisher"
        }
    }
}

#[derive(PartialEq, Eq)]
pub struct Routes {
    path: PathBuf,
    entries: Vec<Pin>,
}

// Check canonical path components in both directions. The configuration file
// itself also occupies a slot so that no endpoint can contain the file.
fn reserve(used: &mut Vec<PathBuf>, path: &Path) -> Result<()> {
    let path = PathBuf::from(
        path.canonicalize()?
            .to_str()
            .ok_or(Error::UnsafePath)?
            .to_lowercase(),
    );
    if used
        .iter()
        .any(|other| other.starts_with(&path) || path.starts_with(other))
    {
        return Err(Error::UnsafePath);
    }
    used.push(path);
    Ok(())
}

impl Routes {
    pub fn load(path: &Path) -> Result<Self> {
        Self::inspect(path, None).map(|(routes, _)| routes)
    }

    // Retain the selected lock through the operation. Read each other trusted
    // state while locked to check that route identities still match the pins.
    fn inspect(
        path: &Path,
        selected: Option<&str>,
    ) -> Result<(Self, Option<(ExchangeLock, Config)>)> {
        root(path.parent().ok_or(Error::UnsafePath)?)?;
        selection::validate_name(
            path.file_name()
                .and_then(|n| n.to_str())
                .ok_or(Error::UnsafePath)?,
        )?;
        let file: FileConfig = serde_json::from_slice(&read(path, 64 * 1024)?).map_err(|_| BAD)?;
        if !(1..=32).contains(&file.routes.len()) {
            return Err(BAD);
        }
        let mut used = Vec::new();
        reserve(&mut used, path)?;
        let mut names = BTreeSet::new();
        let mut entries = Vec::new();
        let mut active = None;
        for route in file.routes {
            if route.name.is_empty()
                || route.name.len() > 64
                || !route
                    .name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                || !names.insert(route.name.to_ascii_lowercase())
            {
                return Err(BAD);
            }
            let state = root(&route.state)?;
            reserve(&mut used, &state)?;
            private(&state.metadata()?)?;
            let lock = ExchangeLock::acquire(&state)?;
            let config: Config = serde_json::from_slice(&read(
                &state.join("state.json"),
                ARTIFACT_LIMIT + 128 * 1024,
            )?)
            .map_err(|_| BAD)?;
            config.check(&state)?;
            reserve(&mut used, &config.exchange)?;
            match (&config.source, &route.target) {
                (Some(source), None) => reserve(&mut used, &source.root)?,
                (None, Some(target)) if config.revision > 0 && config.pending.is_none() => {
                    reserve(&mut used, &root(target)?)?
                }
                _ => return Err(BAD),
            }
            let identity = digest(&encode(&(
                &config.public_key,
                &config.exchange,
                &config.source,
            ))?);
            let project = config.project.clone();
            if selected == Some(&route.name) {
                active = Some((lock, config));
            }
            entries.push(Pin {
                route,
                project,
                identity,
            });
        }
        Ok((
            Self {
                path: path.to_owned(),
                entries,
            },
            active,
        ))
    }

    pub fn list(&self) -> Value {
        let routes: Vec<_> = self
            .entries
            .iter()
            .map(|pin| {
                json!({
                    "name":pin.route.name,"project":pin.project,"role":pin.role()
                })
            })
            .collect();
        json!({"routes":routes})
    }

    /// Inspect local replicas and signed inboxes without changing checkpoints.
    pub fn status(&self) -> Value {
        let rows: Vec<_> = self
            .entries
            .iter()
            .map(|pin| {
                let mut row =
                    json!({"name":pin.route.name,"project":pin.project,"role":pin.role()});
                match self.inspect_route(pin) {
                    Ok((local, available, status)) => {
                        row["local"] = json!(local);
                        row["available"] = json!(available);
                        row["status"] = json!(status);
                    }
                    Err(e) => {
                        row["status"] = json!("BLOCKED");
                        row["error"] = json!(e.code());
                    }
                }
                row
            })
            .collect();
        json!({"routes":rows})
    }

    fn inspect_route(&self, pin: &Pin) -> Result<(usize, usize, &'static str)> {
        let (current, active) = Self::inspect(&self.path, Some(&pin.route.name))?;
        if self != &current {
            return Err(CHANGED);
        }
        let (_lock, config) = active.ok_or(CHANGED)?;
        let mut local = 0;
        let history = config.inspect_history(|snapshot| {
            if let Some(parent) = &pin.route.target {
                let path = parent.join(format!("{:08}", snapshot.revision));
                match fs::symlink_metadata(&path) {
                    Ok(_) => {
                        check_tree(snapshot, &path)?;
                        local = snapshot.revision;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            }
            Ok(())
        })?;
        let available = history.latest.as_ref().map_or(0, |s| s.revision);
        let status = if config.source.is_some() {
            local = config.revision;
            if config.pending.is_some() {
                "PENDING"
            } else {
                "PUBLISHER"
            }
        } else if local < available {
            "UPDATE_AVAILABLE"
        } else {
            "CURRENT"
        };
        Ok((local, available, status))
    }

    pub fn run(&self, name: &str, op: &str, expect: Option<&str>) -> Result<Value> {
        let pin = self
            .entries
            .iter()
            .find(|p| p.route.name == name)
            .ok_or(BAD)?;
        let (current, active) = Self::inspect(&self.path, Some(name))?;
        if self != &current {
            return Err(CHANGED);
        }
        let (_lock, mut config) = active.ok_or(CHANGED)?;
        let route = &pin.route;
        let mut report = match (route.target.as_ref(), op, expect) {
            (None, "preview", None) | (None, "publish", Some(_)) => {
                config.publish(&route.state, expect)?
            }
            (Some(parent), "verify" | "receive", None) => {
                let history = config.history()?;
                config.advance(&history)?;
                let mut status = config.status();
                if op == "receive" {
                    let snapshot = history.latest.as_ref().ok_or(INVALID)?;
                    let target = parent.join(format!("{:08}", config.revision));
                    let exists = match fs::symlink_metadata(&target) {
                        Ok(_) => {
                            check_tree(snapshot, &target)?;
                            true
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                        Err(e) => return Err(e.into()),
                    };
                    config.checkpoint(&route.state)?;
                    if !exists {
                        receive(snapshot, &fresh(&target)?)?;
                    }
                    status["already_received"] = json!(exists);
                }
                status
            }
            _ => return Err(USAGE),
        };
        report["name"] = json!(name);
        report["role"] = json!(pin.role());
        Ok(report)
    }
}

// Compare every exact directory entry, including case and empty directories.
// Never follow an unexpected entry or a link.
fn check_tree(snapshot: &Snapshot, target: &Path) -> Result<()> {
    let mut expected = BTreeMap::new();
    for note in &snapshot.files {
        let path = target.join(&note.path);
        let mut parent = path.parent().ok_or(OCCUPIED)?;
        while parent != target {
            expected.insert(parent.to_owned(), None);
            parent = parent.parent().ok_or(OCCUPIED)?;
        }
        expected.insert(path, Some(note.text.as_bytes()));
    }
    let mut dirs = vec![target.to_owned()];
    while let Some(dir) = dirs.pop() {
        root(&dir)?;
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            match expected.remove(&path).ok_or(OCCUPIED)? {
                None => dirs.push(path),
                Some(bytes) => {
                    if read(&path, bytes.len())? != bytes {
                        return Err(OCCUPIED);
                    }
                }
            }
        }
    }
    if !expected.is_empty() {
        return Err(OCCUPIED);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_operation_unlocks_even_if_a_process_inherited_the_handle() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("client.lock");
        fs::write(&path, b"").unwrap();
        let lock = ExchangeLock::acquire(tmp.path()).unwrap();
        let inherited = lock.0.try_clone().unwrap();
        assert!(ExchangeLock::acquire(tmp.path()).is_err());
        drop(lock);
        selection::open_single_file(&path)
            .unwrap()
            .try_lock()
            .unwrap();
        drop(inherited);
    }

    #[test]
    fn config_under_target_rejected_and_repeat_requires_exact_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let p = |leaf: &str| base.join(leaf).to_str().unwrap().to_owned();
        for dir in ["notes", "relay", "inbox"] {
            fs::create_dir(base.join(dir)).unwrap();
        }
        fs::write(base.join("notes/one.md"), "approved").unwrap();
        let invoke = |op: &str, state: &str, opts: &[&str]| {
            let mut args = vec![op.to_owned(), "--state".into(), p(state)];
            args.extend(opts.iter().map(|s| s.to_string()));
            super::super::run(&args).unwrap()
        };
        invoke(
            "init",
            "writer",
            &[
                "--project",
                "test",
                "--source",
                &p("notes"),
                "--exchange",
                &p("relay"),
                "--file",
                "one.md",
            ],
        );
        let preview = invoke("preview", "writer", &[]);
        let signed = invoke(
            "publish",
            "writer",
            &["--expect", preview["review"].as_str().unwrap()],
        );
        invoke(
            "trust",
            "reader",
            &[
                "--project",
                "test",
                "--exchange",
                &p("relay"),
                "--head",
                signed["head"].as_str().unwrap(),
                "--public-key",
                signed["public_key"].as_str().unwrap(),
            ],
        );
        let config =
            json!({"routes":[{"name":"in","state":p("reader"),"target":p("inbox")}]}).to_string();
        fs::write(p("inbox/bad"), &config).unwrap();
        assert!(Routes::load(Path::new(&p("inbox/bad"))).is_err());
        fs::write(p("routes.json"), &config).unwrap();
        let routes = Routes::load(Path::new(&p("routes.json"))).unwrap();
        let both=json!({"routes":[{"name":"in","state":p("reader"),"target":p("inbox")},{"name":"out","state":p("writer")}]}).to_string();
        fs::write(p("overlap.json"), both).unwrap();
        assert!(Routes::load(Path::new(&p("overlap.json"))).is_err());
        assert!(routes.run("in", "preview", None).is_err());
        assert!(routes.run("in", "publish", Some("invalid")).is_err());
        assert_eq!(routes.list()["routes"][0]["role"], "reader");
        let original = fs::read(p("reader/state.json")).unwrap();
        let mut reconfigured: Value = serde_json::from_slice(&original).unwrap();
        reconfigured["project"] = json!("different");
        fs::write(p("reader/state.json"), reconfigured.to_string()).unwrap();
        assert_eq!(
            routes.run("in", "verify", None).unwrap_err().code(),
            "EXCHANGE_ROUTE_CHANGED"
        );
        fs::write(p("reader/state.json"), &original).unwrap();
        routes.run("in", "verify", None).unwrap();
        assert_eq!(fs::read(p("reader/state.json")).unwrap(), original);
        let receive = || routes.run("in", "receive", None);
        assert_eq!(receive().unwrap()["already_received"], false);
        assert_eq!(receive().unwrap()["already_received"], true);
        fs::create_dir(p("inbox/00000001/extra")).unwrap();
        assert!(receive().is_err());
        assert_eq!(
            fs::read_to_string(p("inbox/00000001/one.md")).unwrap(),
            "approved"
        );
        fs::write(p("routes.json"), "{}").unwrap();
        assert!(routes.run("in", "verify", None).is_err());
    }
}
