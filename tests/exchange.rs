//! Black-box checks for signed, single-publisher exchange.
#[path = "exchange/routes.rs"]
mod routes;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

struct Lab(TempDir);
impl Lab {
    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn new() -> Self {
        let lab = Self(tempdir().unwrap());
        for dir in ["source/topic", "relay", "unrelated"] {
            fs::create_dir_all(lab.path(dir)).unwrap();
        }
        fs::write(lab.path("source/topic/note.md"), "first\r\n").unwrap();
        fs::write(lab.path("source/private.md"), "PRIVATE_CONTENT").unwrap();
        fs::write(lab.path("unrelated/original"), "preserve").unwrap();
        lab
    }
    fn run(&self, op: &str, state: &str, options: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mergesync"));
        cmd.current_dir(self.0.path())
            .env("MERGESYNC_HOME", self.path("unsynced"))
            .args(["exchange", op, "--state"])
            .arg(self.path(state));
        for (k, v) in options {
            cmd.arg(k);
            if matches!(*k, "--exchange" | "--source" | "--to") {
                cmd.arg(self.path(v));
            } else {
                cmd.arg(v);
            }
        }
        cmd.arg("--json").output().unwrap()
    }
    fn ok(&self, op: &str, state: &str, options: &[(&str, &str)]) -> Value {
        let out = self.run(op, state, options);
        assert!(
            out.status.success(),
            "{op}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn init(&self) {
        self.ok(
            "init",
            "writer",
            &[
                ("--source", "source"),
                ("--project", "example"),
                ("--exchange", "relay"),
                ("--file", "topic/note.md"),
            ],
        );
    }
    fn publish(&self) -> Value {
        let review = self.ok("preview", "writer", &[]);
        self.ok(
            "publish",
            "writer",
            &[("--expect", review["review"].as_str().unwrap())],
        )
    }
    fn trust(&self, publication: &Value) {
        self.ok(
            "trust",
            "reader",
            &[
                ("--project", "example"),
                ("--exchange", "relay"),
                ("--public-key", publication["public_key"].as_str().unwrap()),
                ("--head", publication["head"].as_str().unwrap()),
            ],
        );
    }
}

#[test]
fn export_is_explicit_and_never_writes_back() {
    let lab = Lab::new();
    lab.init();
    let first = lab.publish();
    assert_eq!(first["revision"], 1);
    lab.trust(&first);
    let status = lab.ok("verify", "reader", &[]);
    assert_eq!(status["head"], first["head"]);
    lab.ok("receive", "reader", &[("--to", "copy")]);
    assert_eq!(
        fs::read(lab.path("copy/topic/note.md")).unwrap(),
        b"first\r\n"
    );
    assert!(!lab.path("copy/private.md").exists());
    fs::write(lab.path("copy/topic/note.md"), "local only").unwrap();
    assert!(
        !lab.run("receive", "reader", &[("--to", "copy")])
            .status
            .success()
    );
    assert!(
        !lab.run("receive", "reader", &[("--to", "source")])
            .status
            .success()
    );
    assert!(
        !lab.run("publish", "reader", &[("--expect", "wrong")])
            .status
            .success()
    );
    assert_eq!(
        fs::read(lab.path("source/topic/note.md")).unwrap(),
        b"first\r\n"
    );
    assert_eq!(
        fs::read(lab.path("copy/topic/note.md")).unwrap(),
        b"local only"
    );
    assert_eq!(
        fs::read(lab.path("unrelated/original")).unwrap(),
        b"preserve"
    );
    assert!(!lab.path("unsynced").exists());
}

fn blobs(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            assert!(p.is_file());
            let bytes = fs::read(&p).unwrap();
            (p, bytes)
        })
        .collect()
}

#[test]
fn rejects_partial_deliveries_tampering_and_rollback_without_writing() {
    let lab = Lab::new();
    lab.init();
    let first = lab.publish();
    lab.trust(&first);
    let initial = blobs(&lab.path("relay"));
    assert_eq!(initial.len(), 1);
    fs::write(lab.path("source/topic/note.md"), "second – 中文\n").unwrap();
    let second = lab.publish();
    let all = blobs(&lab.path("relay"));
    assert_eq!(all.len(), 2);
    let (old, original) = initial.iter().next().unwrap();
    let (new, current) = all.iter().find(|(p, _)| !initial.contains_key(*p)).unwrap();
    let deny = || {
        assert!(
            !lab.run("receive", "reader", &[("--to", "quarantine")])
                .status
                .success()
        );
        assert!(!lab.path("quarantine").exists());
    };
    fs::remove_file(old).unwrap();
    deny();
    fs::write(old, original).unwrap();
    fs::write(new, &current[..current.len() / 2]).unwrap();
    deny();
    let mut broken = current.clone();
    broken[current.len() / 2] ^= 1;
    fs::write(new, &broken).unwrap();
    deny();
    fs::write(new, current).unwrap();
    let extra = lab.path("relay/replica (conflicted copy).json");
    fs::write(&extra, current).unwrap();
    deny();
    fs::remove_file(extra).unwrap();
    let checked = lab.ok("receive", "reader", &[("--to", "copy2")]);
    assert_eq!(checked["head"], second["head"]);
    assert_eq!(
        fs::read(lab.path("copy2/topic/note.md")).unwrap(),
        "second – 中文\n".as_bytes()
    );
    fs::remove_file(new).unwrap();
    deny();
    assert!(!lab.run("verify", "reader", &[]).status.success());
    fs::write(new, current).unwrap();
    assert_eq!(lab.ok("verify", "reader", &[])["head"], second["head"]);
    assert_eq!(blobs(&lab.path("relay")), all);
}

#[test]
fn bootstrap_must_bind_the_expected_project_key_and_head() {
    let lab = Lab::new();
    lab.init();
    let first = lab.publish();
    let other = Lab::new();
    other.init();
    let foreign = other.publish();
    let key = first["public_key"].as_str().unwrap();
    let head = first["head"].as_str().unwrap();
    for (state, project, pk, tip) in [
        ("other-project", "other", key, head),
        (
            "other-key",
            "example",
            foreign["public_key"].as_str().unwrap(),
            head,
        ),
        (
            "other-head",
            "example",
            key,
            foreign["head"].as_str().unwrap(),
        ),
    ] {
        let out = lab.run(
            "trust",
            state,
            &[
                ("--project", project),
                ("--exchange", "relay"),
                ("--public-key", pk),
                ("--head", tip),
            ],
        );
        assert!(!out.status.success());
        assert!(
            !lab.run("receive", state, &[("--to", "copy")])
                .status
                .success()
        );
        assert!(!lab.path("copy").exists());
    }
    lab.trust(&first);
    let (file, _) = blobs(&lab.path("relay")).into_iter().next().unwrap();
    let (_, bytes) = blobs(&other.path("relay")).into_iter().next().unwrap();
    fs::write(file, bytes).unwrap();
    assert!(!lab.run("verify", "reader", &[]).status.success());
    assert!(
        !lab.run("receive", "reader", &[("--to", "copy")])
            .status
            .success()
    );
    assert!(!lab.path("copy").exists());
}

#[test]
fn age_identity_in_markdown_stops_exchange_review() {
    let lab = Lab::new();
    lab.init();
    for marker in ["AGE-SECRET-KEY-1", "AGE-SECRET-KEY-PQ-1"] {
        fs::write(
            lab.path("source/topic/note.md"),
            format!("note\n{marker}SYNTHETIC"),
        )
        .unwrap();
        let out = lab.run("preview", "writer", &[]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stderr, b"mergesync: SENSITIVE_FILE\n");
        assert!(out.stdout.is_empty());
        assert!(blobs(&lab.path("relay")).is_empty());
    }
    assert_eq!(
        fs::read(lab.path("unrelated/original")).unwrap(),
        b"preserve"
    );
}

#[test]
fn source_review_and_local_state_must_not_be_bypassed() {
    let lab = Lab::new();
    for (state, source, dest, file) in [
        ("bad1", "source", "relay", "../private.md"),
        ("bad2", "source", "relay", "topic/../../private.md"),
        ("source/state", "source", "relay", "topic/note.md"),
        ("relay/state", "source", "relay", "topic/note.md"),
        ("bad3", "source", "source/topic", "topic/note.md"),
    ] {
        assert!(
            !lab.run(
                "init",
                state,
                &[
                    ("--source", source),
                    ("--project", "example"),
                    ("--exchange", dest),
                    ("--file", file)
                ]
            )
            .status
            .success()
        );
        assert!(!lab.path(state).exists());
    }
    lab.init();
    let review = lab.ok("preview", "writer", &[]);
    let token = review["review"].as_str().unwrap();
    fs::write(lab.path("source/topic/note.md"), "changed after preview").unwrap();
    assert!(
        !lab.run("publish", "writer", &[("--expect", token)])
            .status
            .success()
    );
    assert!(blobs(&lab.path("relay")).is_empty());
    assert!(lab.run("publish", "writer", &[]).status.code() != Some(0));
    fs::write(
        lab.path("source/topic/note.md"),
        "-----BEGIN PRIVATE KEY-----",
    )
    .unwrap();
    assert!(!lab.run("preview", "writer", &[]).status.success());
    assert!(blobs(&lab.path("relay")).is_empty());
}

#[test]
fn same_review_retries_one_publication_and_altered_plaintext_never_lands() {
    let lab = Lab::new();
    lab.init();
    let review = lab.ok("preview", "writer", &[]);
    let options = [("--expect", review["review"].as_str().unwrap())];
    let first = lab.ok("publish", "writer", &options);
    lab.trust(&first);
    assert_eq!(lab.ok("publish", "writer", &options), first);
    assert_eq!(blobs(&lab.path("relay")).len(), 1);
    fs::write(lab.path("source/topic/note.md"), "second").unwrap();
    lab.publish();
    let (path, bytes) = blobs(&lab.path("relay")).into_iter().next_back().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("second"));
    assert!(!text.contains("PRIVATE_CONTENT"));
    fs::write(&path, text.replace("second", "forged")).unwrap();
    assert!(
        !lab.run("receive", "reader", &[("--to", "new")])
            .status
            .success()
    );
    assert!(!lab.path("new").exists());
    fs::write(&path, text).unwrap();
    assert_eq!(
        lab.ok("receive", "reader", &[("--to", "new")])["revision"],
        2
    );
    assert_eq!(fs::read(lab.path("new/topic/note.md")).unwrap(), b"second");
}
