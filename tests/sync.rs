use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

struct Lab(TempDir);

fn ok(out: Output) -> Value {
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

impl Lab {
    fn new() -> Self {
        let lab = Self(tempdir().unwrap());
        for client in ["a", "b", "c"] {
            fs::create_dir_all(lab.dir(client).join("notes")).unwrap();
            lab.put(client, ".syncignore", "*.tmp\n");
            fs::create_dir(lab.dir(&format!("{client}-state"))).unwrap();
        }
        fs::create_dir(lab.dir("share")).unwrap();
        let init = lab.run("a", "init");
        assert!(init.status.success(), "{init:?}");
        lab
    }
    fn dir(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn put(&self, client: &str, name: &str, bytes: &str) {
        let path = self.dir(client).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    fn read(&self, client: &str) -> String {
        fs::read_to_string(self.dir(client).join("notes/n.md")).unwrap()
    }
    fn cmd(&self, client: &str, op: &str) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mergesync"));
        cmd.current_dir(self.dir(client))
            .env("MERGESYNC_HOME", self.dir("profiles"))
            .args([op, "--id", "demo", "--target"])
            .arg(self.dir("share"))
            .arg("--json");
        if op != "init" {
            cmd.args(["--root", "notes", "--project"])
                .arg(self.dir(client))
                .arg("--state")
                .arg(self.dir(&format!("{client}-state")));
        }
        cmd
    }
    fn run(&self, c: &str, op: &str) -> Output {
        self.cmd(c, op).output().unwrap()
    }
    fn sync(&self, c: &str) -> Value {
        ok(self.run(c, "sync"))
    }
    fn seed(&self) {
        self.put("a", "notes/n.md", "first\nmiddle\nlast\n");
        assert_eq!(self.sync("a")["revision"], 1);
        assert_eq!(ok(self.run("b", "restore"))["revision"], 1);
    }
}

#[test]
fn versioned_round_trip_preserves_product_git_and_skips_identical_bytes() {
    let lab = Lab::new();
    git(&lab.dir("a"), &["init", "-q"]);
    lab.put("a", "notes/nested/one.md", "one\r\n");
    lab.put("a", "notes/private.tmp", "skip");
    let before = git(&lab.dir("a"), &["status", "--porcelain"]);
    let result = lab.sync("a");
    assert_eq!(result["mode"], "UNSIGNED_PLAINTEXT");
    assert_eq!(result["revision"], 1);
    assert_eq!(before, git(&lab.dir("a"), &["status", "--porcelain"]));
    assert_eq!(lab.sync("a")["revision"], 1);
    lab.put("a", "notes/n.md", "two");
    assert_eq!(ok(lab.run("a", "status"))["local_changed"], true);
    assert_eq!(lab.sync("a")["revision"], 2);
    assert_eq!(ok(lab.run("b", "restore"))["revision"], 2);
    assert_eq!(lab.read("b"), "two");
    assert_eq!(
        fs::read(lab.dir("b/notes/nested/one.md")).unwrap(),
        b"one\r\n"
    );
    assert!(!lab.dir("b/notes/private.tmp").exists());
    assert_eq!(ok(lab.run("b", "status"))["remote"], "UP_TO_DATE");
    ok(lab
        .cmd("c", "restore")
        .args(["--revision", "1"])
        .output()
        .unwrap());
    assert!(!lab.dir("c/notes/n.md").exists());
    assert!(lab.dir("c/notes/nested/one.md").is_file());
}

#[test]
fn refuses_missing_corrupt_or_untrusted_history_before_writing() {
    let lab = Lab::new();
    lab.seed();
    lab.put("a", "notes/n.md", "next");
    lab.sync("a");
    lab.put("c", ".syncignore", "*.md\n");
    let denied = lab.run("c", "restore");
    assert!(String::from_utf8_lossy(&denied.stderr).contains("SCOPE_CHANGED"));
    assert!(!lab.dir("c/notes/n.md").exists());
    // Use a clean local journal so a policy mismatch cannot mask a corrupt bundle.
    fs::rename(lab.dir("c-state"), lab.dir("old-state")).unwrap();
    fs::create_dir(lab.dir("c-state")).unwrap();
    lab.put("c", ".syncignore", "*.tmp\n");
    let bundle = fs::read_dir(lab.dir("share"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "bundle"))
        .unwrap();
    let data = fs::read(&bundle).unwrap();
    fs::remove_file(&bundle).unwrap();
    assert!(!lab.run("c", "restore").status.success());
    fs::write(&bundle, &data[..data.len() / 2]).unwrap();
    let corrupt = lab.run("c", "restore");
    assert!(String::from_utf8_lossy(&corrupt.stderr).contains("INVALID_HISTORY"));
    assert!(!lab.dir("c/notes/n.md").exists());
    fs::write(&bundle, data).unwrap();
    ok(lab.run("c", "restore"));
    assert_eq!(lab.read("c"), "next");
}
#[test]
fn wrong_identity_or_protection_request_cannot_publish() {
    let lab = Lab::new();
    for flag in ["--sign", "--encrypt"] {
        assert!(
            !lab.cmd("a", "sync")
                .arg(flag)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let out = Command::new(env!("CARGO_BIN_EXE_mergesync"))
        .args(["sync", "--id", "wrong", "--target"])
        .arg(lab.dir("share"))
        .arg("--project")
        .arg(lab.dir("a"))
        .args(["--root", "notes", "--state"])
        .arg(lab.dir("a-state"))
        .arg("--json")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(fs::read_dir(lab.dir("share")).unwrap().count(), 1);
}

#[test]
fn offline_edits_merge_and_both_clients_converge() {
    let lab = Lab::new();
    lab.seed();
    lab.put("a", "notes/n.md", "A\nmiddle\nlast\n");
    lab.put("b", "notes/n.md", "first\nmiddle\nB\n");
    lab.sync("a");
    assert_eq!(lab.sync("b")["revision"], 3);
    assert_eq!(lab.read("b"), "A\nmiddle\nB\n");
    lab.sync("a");
    ok(lab.run("c", "restore"));
    assert_eq!(lab.read("a"), lab.read("b"));
    assert_eq!(lab.read("c"), lab.read("b"));
}

#[test]
fn conflict_keeps_originals_and_does_not_publish() {
    for delete in [false, true] {
        let lab = Lab::new();
        lab.seed();
        if delete {
            fs::remove_file(lab.dir("a/notes/n.md")).unwrap();
        } else {
            lab.put("a", "notes/n.md", "from a");
        }
        lab.put("b", "notes/n.md", "from b");
        lab.sync("a");
        let failure = lab.run("b", "sync");
        assert!(!failure.status.success());
        assert!(
            String::from_utf8_lossy(&failure.stderr).contains("CONFLICT"),
            "{failure:?}"
        );
        assert_eq!(lab.read("b"), "from b");
        let status = ok(lab.run("b", "status"));
        assert_eq!(status["revision"], 2);
        assert_eq!(status["pending"], 1);
    }
}

#[test]
fn reconnect_replays_exact_pending_capture_before_new_bytes() {
    let lab = Lab::new();
    lab.seed();
    fs::rename(lab.dir("share"), lab.dir("offline")).unwrap();
    lab.put("a", "notes/n.md", "pending");
    assert!(!lab.run("a", "sync").status.success());
    assert!(!lab.dir("share").exists());
    let status = ok(lab.run("a", "status"));
    assert_eq!(status["remote"], "OFFLINE");
    assert_eq!(status["pending"], 1);
    lab.put("a", "notes/n.md", "later");
    fs::rename(lab.dir("offline"), lab.dir("share")).unwrap();
    assert_eq!(lab.sync("a")["revision"], 3);
    ok(lab
        .cmd("c", "restore")
        .args(["--revision", "2"])
        .output()
        .unwrap());
    assert_eq!(lab.read("c"), "pending");
    lab.sync("b");
    assert_eq!(lab.read("b"), "later");
}

#[test]
fn simultaneous_writers_cannot_lose_an_update() {
    let lab = Lab::new();
    lab.seed();
    lab.put("a", "notes/a", "A");
    lab.put("b", "notes/b", "B");
    let run = |c| {
        lab.cmd(c, "sync")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let a = run("a");
    let b = run("b");
    for child in [a, b] {
        ok(child.wait_with_output().unwrap());
    }
    assert_eq!(ok(lab.run("c", "restore"))["revision"], 3);
    for name in ["a", "b"] {
        assert!(lab.dir(&format!("c/notes/{name}")).exists());
    }
}

#[test]
fn push_captures_successful_refs_only_and_reports_backup_failure_separately() {
    let lab = Lab::new();
    let dir = lab.dir("a");
    git(&dir, &["init", "-q", "-b", "feature"]);
    git(&dir, &["init", "-q", "--bare", "../product.git"]);
    git(&dir, &["remote", "add", "origin", "../product.git"]);
    lab.put("a", "code", "1");
    lab.put("a", "notes/n.md", "first");
    git(&dir, &["add", "code"]);
    let commit = || {
        git(
            &dir,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "-qm",
                "product",
            ],
        )
    };
    commit();
    let push = |remote: &str| {
        lab.cmd("a", "push")
            .args(["--remote", remote, "--branch", "feature"])
            .output()
            .unwrap()
    };
    assert_eq!(ok(lab.run("a", "status"))["revision"], 0);
    assert!(!push("missing").status.success());
    assert_eq!(ok(lab.run("a", "status"))["revision"], 0);
    assert_eq!(ok(push("origin"))["revision"], 1);
    lab.put("a", "notes/n.md", "second");
    assert_eq!(ok(push("origin"))["revision"], 1);
    lab.put("a", "code", "2");
    git(&dir, &["add", "code"]);
    commit();
    fs::rename(lab.dir("share"), lab.dir("offline")).unwrap();
    let out = push("origin");
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("PUSH_SUCCEEDED"),
        "{out:?}"
    );
    assert_eq!(ok(lab.run("a", "status"))["pending"], 1);
    fs::rename(lab.dir("offline"), lab.dir("share")).unwrap();
    lab.put("a", "notes/n.md", "third");
    assert_eq!(lab.sync("a")["revision"], 3);
    ok(lab
        .cmd("c", "restore")
        .args(["--revision", "2"])
        .output()
        .unwrap());
    assert_eq!(lab.read("c"), "second");
}

#[test]
fn status_rejects_bad_bundle_and_same_counter_rewrite() {
    let lab = Lab::new();
    lab.seed();
    let file = lab.dir("share/0000000000000001.json");
    let original = fs::read(&file).unwrap();
    let mut revision: Value = serde_json::from_slice(&original).unwrap();
    let bundle = lab.dir(&format!(
        "share/{}.bundle",
        revision["bundle_sha256"].as_str().unwrap()
    ));
    let intact = fs::read(&bundle).unwrap();
    fs::write(&bundle, b"truncated").unwrap();
    assert!(!lab.run("a", "status").status.success());
    fs::write(bundle, intact).unwrap();
    revision["source"] = Value::from("a".repeat(40));
    fs::write(file, serde_json::to_vec(&revision).unwrap()).unwrap();
    assert!(!lab.run("b", "sync").status.success());
}

#[test]
fn explicit_conflict_resolution_requires_review_of_the_current_tip() {
    let lab = Lab::new();
    lab.seed();
    lab.put("a", "notes/n.md", "left");
    lab.put("b", "notes/n.md", "right");
    lab.sync("a");
    assert!(!lab.run("b", "sync").status.success());
    let status = ok(lab.run("b", "status"));
    assert_eq!(status["remote"], "CONFLICT");
    let head = status["conflict"].as_str().unwrap();
    let resolve = |reviewed: &str| {
        lab.cmd("b", "resolve")
            .args(["--reviewed", reviewed])
            .output()
            .unwrap()
    };
    assert!(!resolve(&"f".repeat(40)).status.success());
    lab.put("b", "notes/n.md", "both");
    assert_eq!(ok(resolve(head))["revision"], 3);
    ok(lab.run("c", "restore"));
    assert_eq!(lab.read("c"), "both");
}

#[test]
fn interrupted_apply_is_not_recaptured_as_a_local_edit() {
    let lab = Lab::new();
    lab.seed();
    lab.put("a", "notes/added", "new");
    lab.put("a", "notes/z", "later");
    lab.sync("a");
    // A directory in the way of the second file prevents replacement.
    fs::create_dir(lab.dir("b/notes/z")).unwrap();
    assert!(!lab.run("b", "sync").status.success());
    assert_eq!(ok(lab.run("b", "status"))["remote"], "APPLY_PENDING");
    fs::remove_dir(lab.dir("b/notes/z")).unwrap();
    assert_eq!(lab.sync("b")["revision"], 2);
    assert_eq!(fs::read(lab.dir("b/notes/z")).unwrap(), b"later");
}

#[test]
fn partial_product_push_only_records_successful_refs_and_keeps_hooks() {
    let lab = Lab::new();
    let p = lab.dir("a");
    git(&p, &["init", "-q", "-b", "feature"]);
    git(&p, &["init", "-q", "--bare", "../product.git"]);
    git(&p, &["remote", "add", "origin", "../product.git"]);
    let commit = |v: &str| {
        lab.put("a", "code", v);
        git(&p, &["add", "code"]);
        git(
            &p,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "-qm",
                "product",
            ],
        );
    };
    commit("old");
    git(&p, &["branch", "rejected"]);
    commit("new");
    git(&p, &["push", "origin", "feature:rejected"]);
    lab.put("a", "notes/n.md", "one");
    lab.put("a", ".git/hooks/unchanged", "unchanged");
    let output = lab
        .cmd("a", "push")
        .args([
            "--remote", "origin", "--branch", "rejected", "--branch", "feature",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("PARTIAL_PUSH_BACKUP_VERIFIED"),
        "{output:?}"
    );
    let manifest: Value =
        serde_json::from_slice(&fs::read(lab.dir("share/0000000000000001.json")).unwrap()).unwrap();
    assert_eq!(manifest["events"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["events"][0]["reference"], "refs/heads/feature");
    assert_eq!(
        fs::read(lab.dir("a/.git/hooks/unchanged")).unwrap(),
        b"unchanged"
    );
    assert!(
        !lab.cmd("a", "push")
            .args(["--remote", "origin", "--branch", "feature"])
            .env("MERGESYNC_PUSH_ACTIVE", "1")
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn divergent_renames_do_not_duplicate_or_drop_a_file() {
    let lab = Lab::new();
    lab.seed();
    for client in ["a", "b"] {
        fs::rename(
            lab.dir(client).join("notes/n.md"),
            lab.dir(client).join(format!("notes/{client}.md")),
        )
        .unwrap();
    }
    lab.sync("a");
    let out = lab.run("b", "sync");
    assert!(!out.status.success());
    assert_eq!(ok(lab.run("b", "status"))["remote"], "CONFLICT");
    assert!(!lab.dir("b/notes/a.md").exists());
    assert!(lab.dir("b/notes/b.md").exists());
}

#[test]
fn refuse_a_rolled_back_target_even_if_the_client_has_new_edits() {
    let lab = Lab::new();
    lab.seed();
    lab.put("a", "notes/n.md", "second");
    lab.sync("a");
    fs::remove_file(lab.dir("share/0000000000000002.json")).unwrap();
    lab.put("a", "notes/n.md", "third");
    let out = lab.run("a", "sync");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("DIVERGED_HISTORY"));
    assert_eq!(lab.read("a"), "third");
    assert!(!lab.dir("share/0000000000000002.json").exists());
}

#[test]
fn short_status_shows_mode_and_first_import_does_not_replace_local_work() {
    let lab = Lab::new();
    lab.seed();
    lab.put("c", "notes/n.md", "independent");
    assert!(!lab.run("c", "restore").status.success());
    assert!(!lab.run("c", "sync").status.success());
    let out = Command::new(env!("CARGO_BIN_EXE_mergesync"))
        .args([
            "status",
            "--short",
            "--root",
            "notes",
            "--id",
            "demo",
            "--project",
        ])
        .arg(lab.dir("c"))
        .arg("--state")
        .arg(lab.dir("c-state"))
        .arg("--target")
        .arg(lab.dir("share"))
        .output()
        .unwrap();
    assert!(out.status.success());
    let line = String::from_utf8(out.stdout).unwrap();
    assert!(line.contains("UNSIGNED_PLAINTEXT") && line.contains("CONFLICT"));
    assert_eq!(lab.read("c"), "independent");
}

#[test]
fn product_push_never_silently_advances_from_an_external_push() {
    let lab = Lab::new();
    let dir = lab.dir("a");
    git(&dir, &["init", "-q", "-b", "feature"]);
    git(&dir, &["init", "-q", "--bare", "../product.git"]);
    git(&dir, &["remote", "add", "origin", "../product.git"]);
    lab.put("a", "code", "1");
    lab.put("a", "notes/n.md", "local");
    git(&dir, &["add", "code"]);
    git(
        &dir,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.org",
            "commit",
            "-qm",
            "product",
        ],
    );
    git(&dir, &["push", "origin", "feature"]);
    let out = ok(lab
        .cmd("a", "push")
        .args(["--remote", "origin", "--branch", "feature"])
        .output()
        .unwrap());
    assert_eq!(out["missed_capture"], true);
    assert_eq!(out["product_push"], "UNCHANGED");
    assert_eq!(out["revision"], 0);
}

#[test]
fn restore_refuses_nested_storage_and_retains_nonselected_files() {
    let lab = Lab::new();
    lab.seed();
    lab.put("c", "notes/keep.tmp", "unchanged");
    let out = Command::new(env!("CARGO_BIN_EXE_mergesync"))
        .args(["sync", "--id", "demo", "--project"])
        .arg(lab.dir("c"))
        .args(["--root", "notes", "--state"])
        .arg(lab.dir("c/notes"))
        .arg("--target")
        .arg(lab.dir("share"))
        .arg("--json")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("UNSAFE_PATH"));
    ok(lab.run("c", "restore"));
    assert_eq!(fs::read(lab.dir("c/notes/keep.tmp")).unwrap(), b"unchanged");
}
