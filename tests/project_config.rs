use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

#[path = "project_config/clean.rs"]
mod clean;
#[path = "project_config/deletion.rs"]
mod deletion;
#[path = "project_config/encryption.rs"]
mod encryption;
#[path = "project_config/history.rs"]
mod history;
#[path = "project_config/identity.rs"]
mod identity;
#[path = "project_config/inspection.rs"]
mod inspection;
#[cfg(feature = "mcp")]
#[path = "project_config/interaction.rs"]
mod interaction;
#[cfg(feature = "mcp")]
#[path = "project_config/mcp.rs"]
mod mcp;
#[path = "project_config/migrate.rs"]
mod migrate;
#[path = "project_config/onboarding.rs"]
mod onboarding;
#[path = "project_config/protection.rs"]
mod protection;
#[path = "project_config/reseed.rs"]
mod reseed;
#[path = "project_config/saves.rs"]
mod saves;
#[path = "project_config/selection_upgrade.rs"]
mod selection_upgrade;
#[path = "project_config/signing.rs"]
mod signing;
#[path = "project_config/switch.rs"]
mod switch;

struct Lab(TempDir);

impl Lab {
    fn new() -> Self {
        let lab = Self(tempdir().unwrap());
        for path in [
            "alpha/.git",
            "alpha/notes/sub",
            "alpha/src",
            "beta/.git",
            "beta/notes",
            "exchange",
            "older-state",
        ] {
            fs::create_dir_all(lab.dir(path)).unwrap();
        }
        for project in ["alpha", "beta"] {
            fs::write(lab.dir(project).join(".syncignore"), b"*.tmp\n").unwrap();
        }
        fs::write(lab.dir("alpha/notes/sub/file.md"), b"client A").unwrap();
        fs::write(lab.dir("alpha/src/private.rs"), b"keep local").unwrap();
        lab
    }
    fn dir(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn run(&self, cwd: &str, args: &[&str]) -> Output {
        Command::new(if args.first() == Some(&"init") && args.len() > 1 {
            env!("CARGO_BIN_EXE_mergesync")
        } else {
            if cfg!(feature = "short-alias") {
                env!("CARGO_BIN_EXE_ms")
            } else {
                env!("CARGO_BIN_EXE_mergesync")
            }
        })
        .current_dir(self.dir(cwd))
        .env("MERGESYNC_HOME", self.dir("local-home"))
        .args(args)
        .output()
        .unwrap()
    }
    fn success(&self, cwd: &str, args: &[&str]) -> String {
        let out = self.run(cwd, args);
        assert!(out.status.success(), "{cwd} {args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }
    fn init(&self) {
        self.success("alpha/src", &["init", "--id", "lab"]);
        self.success("alpha", &["add", "notes"]);
        self.success(
            "alpha",
            &[
                "remote",
                "add",
                "origin",
                self.dir("exchange").to_str().unwrap(),
                "--init",
                "--unsigned",
            ],
        );
    }
}

#[test]
fn push_from_a_child_discovers_project_and_syncs_without_product_push() {
    let lab = Lab::new();
    lab.init();
    let out = lab.success("alpha/notes/sub", &["push"]);
    assert!(
        out.contains("VERIFIED") && out.contains("revision=1") && out.contains("push=-"),
        "{out}"
    );
    let status: Value =
        serde_json::from_str(&lab.success("alpha/src", &["status", "--json"])).unwrap();
    assert_eq!(status["remote"], "UP_TO_DATE");
    lab.success(
        "beta",
        &[
            "init",
            "--id",
            "lab",
            "--root",
            "notes",
            "--target",
            lab.dir("exchange").to_str().unwrap(),
        ],
    );
    lab.success("beta/notes", &["restore"]);
    assert_eq!(
        fs::read(lab.dir("beta/notes/sub/file.md")).unwrap(),
        b"client A"
    );
    assert!(!lab.dir("beta/src/private.rs").exists());
    fs::write(lab.dir("beta/notes/sub/file.md"), "client B").unwrap();
    lab.success("beta", &["push", "origin"]);
    assert!(lab.success("alpha/src", &["push"]).contains("revision=2"));
    assert_eq!(
        fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(),
        b"client B"
    );
    assert_eq!(fs::read_dir(lab.dir("alpha/.git")).unwrap().count(), 0);
    assert_eq!(fs::read_dir(lab.dir("alpha")).unwrap().count(), 4);
}

#[test]
fn long_form_state_is_reused_and_rules_are_stable_across_working_directories() {
    let lab = Lab::new();
    let target = lab.dir("exchange");
    let path = target.to_str().unwrap();
    let state = lab.dir("older-state");
    fs::write(
        lab.dir("alpha/policy.json"),
        r#"{"excluded":{"suffixes":[".skip"]}}"#,
    )
    .unwrap();
    lab.success(
        "alpha",
        &["init", "--target", path, "--id", "lab", "--short"],
    );
    let flags = [
        "--id",
        "lab",
        "--root",
        "notes",
        "--rules",
        "policy.json",
        "--state",
        state.to_str().unwrap(),
        "--target",
        path,
    ];
    lab.success(
        "alpha",
        &[&["sync", "--project", ".", "--short"][..], &flags].concat(),
    );
    lab.success("alpha", &[&["init"][..], &flags].concat());
    fs::write(lab.dir("alpha/notes/sub/private.skip"), "skip").unwrap();
    assert!(
        lab.success("alpha/notes/sub", &["push"])
            .contains("revision=1")
    );
    let cfg: Value =
        serde_json::from_str(&lab.success("alpha/notes", &["config", "list", "--json"])).unwrap();
    assert_eq!(Path::new(cfg["state"].as_str().unwrap()), state);
    assert_eq!(cfg["id"], "lab");
    assert_eq!(cfg["roots"][0], "notes");
}

#[test]
fn never_inherits_a_parent_configuration_across_a_project_boundary() {
    let lab = Lab::new();
    lab.init();
    fs::create_dir_all(lab.dir("alpha/src/other/deep")).unwrap();
    fs::write(lab.dir("alpha/src/other/.git"), "gitdir: untrusted").unwrap();
    for dir in ["alpha/src/other/deep", "beta", "exchange"] {
        let out = lab.run(dir, &["push"]);
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("NOT_CONFIGURED"),
            "{out:?}"
        );
    }
    assert_eq!(fs::read_dir(lab.dir("exchange")).unwrap().count(), 1);
    assert!(
        !lab.run("alpha", &["push", "--remote", "origin"])
            .status
            .success()
    );
    assert!(
        !lab.run("alpha", &["push", "--branch", "main"])
            .status
            .success()
    );
    assert!(!lab.run("alpha", &["push", "wrong"]).status.success());
    assert!(
        !lab.run("alpha", &["push", "--target", "other"])
            .status
            .success()
    );
}

#[test]
fn config_commands_do_not_silently_replace_a_target_or_widen_selection() {
    let lab = Lab::new();
    lab.init();
    assert!(lab.success("alpha", &["remote", "list"]).contains("origin"));
    assert!(
        lab.success("alpha", &["remote", "test", "origin"])
            .contains("OK")
    );
    assert!(
        !lab.run("alpha", &["init", "--id", "other"])
            .status
            .success()
    );
    assert!(
        !lab.run("alpha", &["remote", "add", "origin", "src"])
            .status
            .success()
    );
    assert!(!lab.run("alpha", &["add", "../beta"]).status.success());
    lab.success("alpha", &["add", "src"]);
    lab.success("alpha", &["remove", "src"]);
    assert_eq!(lab.success("alpha", &["list"]).trim(), "notes");
    lab.success("alpha", &["push"]);
    assert!(!lab.run("alpha", &["add", "src"]).status.success());
    lab.success("alpha", &["remote", "remove", "origin"]);
    assert!(!lab.run("alpha", &["push"]).status.success());
    assert!(lab.dir("exchange/0000000000000001.json").exists());
}

#[test]
fn pull_is_receive_only_and_history_and_diff_do_not_modify_the_project() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["push"]);
    lab.success(
        "beta",
        &[
            "init",
            "--id",
            "lab",
            "--root",
            "notes",
            "--target",
            lab.dir("exchange").to_str().unwrap(),
        ],
    );
    lab.success("beta", &["pull"]);
    lab.success("beta", &["config", "set", "format", "json"]);
    assert_eq!(
        lab.success("beta", &["config", "get", "format", "--short"])
            .trim(),
        "json"
    );
    let health: Value = serde_json::from_str(&lab.success("beta", &["doctor"])).unwrap();
    assert_eq!(health["project_id"], "lab");
    fs::write(lab.dir("beta/notes/sub/file.md"), "local edit").unwrap();
    let diff: Value = serde_json::from_str(&lab.success("beta", &["diff"])).unwrap();
    assert_eq!(diff["modified"][0], "notes/sub/file.md");
    assert!(!lab.run("beta", &["pull"]).status.success());
    assert_eq!(
        fs::read(lab.dir("beta/notes/sub/file.md")).unwrap(),
        b"local edit"
    );
    assert_eq!(
        lab.success("beta", &["log"]),
        lab.success("beta", &["history"])
    );
    assert_eq!(fs::read_dir(lab.dir("exchange")).unwrap().count(), 3);
    lab.success("beta", &["push"]);
    let log: Value = serde_json::from_str(&lab.success("beta", &["log"])).unwrap();
    assert_eq!(log[0]["revision"], 2);
    assert_eq!(log[1]["revision"], 1);
    lab.success("alpha/notes", &["pull"]);
    assert_eq!(
        fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(),
        b"local edit"
    );
}

#[test]
fn init_requires_force_and_keeps_unspecified_settings() {
    let lab = Lab::new();
    assert_eq!(
        lab.success("alpha", &["--version"]).trim(),
        concat!("mergesync ", env!("CARGO_PKG_VERSION"))
    );
    lab.success("alpha/src", &["init"]);
    assert_eq!(
        lab.success("alpha", &["config", "get", "id"]).trim(),
        "alpha"
    );
    assert!(lab.success("alpha", &["status"]).contains("NEEDS_ROOTS"));
    lab.success("alpha", &["config", "set", "format", "json"]);
    let before = lab.success("alpha", &["config"]);
    let out = lab.run("alpha", &["init", "--id", "new"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--force"));
    assert_eq!(lab.success("alpha", &["config"]), before);
    let target = lab.dir("exchange");
    let out = lab.run(
        "alpha",
        &[
            "init",
            "--target",
            target.to_str().unwrap(),
            "--id",
            "other",
        ],
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("ALREADY_CONFIGURED"));
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    lab.success(
        "alpha/src",
        &["init", "--force", "--id", "new", "--root", "notes"],
    );
    let cfg: Value = serde_json::from_str(&lab.success("alpha", &["config"])).unwrap();
    assert_eq!(cfg["id"], "new");
    assert_eq!(cfg["roots"][0], "notes");
    assert_eq!(cfg["format"], "json");
    assert!(!lab.run("alpha", &["push", "--force"]).status.success());
}

#[test]
fn local_reinit_rechecks_history_without_resetting_peers_or_losing_edits() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["push"]);
    lab.success(
        "beta",
        &[
            "init",
            "--id",
            "lab",
            "--root",
            "notes",
            "--target",
            lab.dir("exchange").to_str().unwrap(),
        ],
    );
    lab.success("beta", &["pull"]);
    let before = lab.success("alpha", &["config"]);
    let peer = lab.success("beta", &["status", "--json"]);
    let first = lab.dir("exchange/0000000000000001.json");
    let bytes = fs::read(&first).unwrap();
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    lab.success("alpha/src", &["init", "--force"]);
    fs::rename(lab.dir("offline"), lab.dir("exchange")).unwrap();
    assert_eq!(lab.success("alpha", &["config"]), before);
    assert_eq!(lab.success("beta", &["status", "--json"]), peer);
    let status: Value = serde_json::from_str(&lab.success("alpha", &["status", "--json"])).unwrap();
    assert_eq!(status["applied"], 0);
    assert_eq!(status["revision"], 1);
    fs::remove_file(&first).unwrap();
    let out = lab.run("alpha", &["push"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("DIVERGED_HISTORY"));
    assert!(!first.exists());
    fs::write(&first, &bytes).unwrap();
    fs::write(lab.dir("beta/notes/sub/file.md"), "client B").unwrap();
    lab.success("beta", &["push"]);
    assert!(lab.success("alpha", &["pull"]).contains("applied=2"));
    assert_eq!(fs::read(&first).unwrap(), bytes);
    assert_eq!(
        fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(),
        b"client B"
    );
    fs::write(lab.dir("alpha/notes/sub/file.md"), "unpublished").unwrap();
    let out = lab.run("alpha", &["init", "--force"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("LOCAL_CHANGES"));
    assert_eq!(lab.success("alpha", &["config"]), before);
    assert_eq!(
        fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(),
        b"unpublished"
    );
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    assert!(!lab.run("alpha", &["push"]).status.success());
    let out = lab.run("alpha", &["init", "--force", "--state", "new-state"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("PENDING_WORK"));
    assert_eq!(lab.success("alpha", &["config"]), before);
    assert!(lab.success("alpha", &["status"]).contains("pending=1"));
}

fn pair() -> Lab {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["push"]);
    lab.success(
        "beta",
        &[
            "init",
            "--id",
            "lab",
            "--root",
            "notes",
            "--target",
            lab.dir("exchange").to_str().unwrap(),
        ],
    );
    lab.success("beta", &["pull"]);
    lab
}

fn warning(lab: &Lab) -> String {
    let out = lab.run("beta", &["status"]);
    let message = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && message.contains("REMOTE_REINITIALIZED"),
        "{out:?}"
    );
    message
        .split("--expect ")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn shared_restart_stops_peer_even_at_same_revision_and_requires_current_decision() {
    let lab = pair();
    let path = lab.dir("beta/notes/sub/file.md");
    fs::write(&path, "peer edit").unwrap();
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    assert!(lab.success("alpha", &["status"]).contains("revision=0"));
    let token = warning(&lab);
    for cmd in ["push", "pull", "sync"] {
        assert!(!lab.run("beta", &[cmd]).status.success());
        assert!(!lab.run("beta", &[cmd, "--force"]).status.success());
    }
    fs::write(lab.dir("alpha/notes/sub/file.md"), "new tip").unwrap();
    lab.success("alpha", &["push"]);
    let current = warning(&lab);
    assert_ne!(token, current);
    assert!(
        !lab.run("beta", &["pull", "--force", "--expect", &token])
            .status
            .success()
    );
    assert_eq!(fs::read(&path).unwrap(), b"peer edit");
    lab.success("beta", &["pull", "--force", "--expect", &current]);
    assert_eq!(fs::read(&path).unwrap(), b"new tip");
    assert!(lab.success("beta", &["status"]).contains("UP_TO_DATE"));
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    let next = warning(&lab);
    lab.success("beta", &["pull", "--force", "--expect", &next]);
    assert!(!path.exists());
    assert!(lab.success("beta", &["status"]).contains("revision=0"));
    assert_eq!(
        fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(),
        b"new tip"
    );
}

#[test]
fn shared_restart_allows_explicit_union_or_replacement_only_on_the_reviewed_tip() {
    let lab = pair();
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    fs::write(lab.dir("alpha/notes/only-a.md"), "A").unwrap();
    fs::write(lab.dir("beta/notes/only-b.md"), "B").unwrap();
    lab.success("alpha", &["push"]);
    let token = warning(&lab);
    lab.success("beta", &["sync", "--force", "--expect", &token]);
    lab.success("alpha", &["pull"]);
    assert_eq!(fs::read(lab.dir("beta/notes/only-a.md")).unwrap(), b"A");
    assert_eq!(fs::read(lab.dir("alpha/notes/only-b.md")).unwrap(), b"B");
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    fs::write(lab.dir("alpha/notes/sub/file.md"), "A").unwrap();
    fs::write(lab.dir("beta/notes/sub/file.md"), "B").unwrap();
    lab.success("alpha", &["push"]);
    let token = warning(&lab);
    assert!(
        !lab.run("beta", &["sync", "--force", "--expect", &token])
            .status
            .success()
    );
    assert_eq!(warning(&lab), token);
    lab.success("beta", &["push", "--force", "--expect", &token]);
    lab.success("alpha", &["pull"]);
    assert_eq!(fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(), b"B");
    assert!(lab.success("alpha", &["status"]).contains("revision=2"));
}

#[test]
fn reset_refuses_stale_clients_and_retires_only_committed_snapshots() {
    let lab = pair();
    let share = lab.dir("exchange");
    fs::write(share.join("other.bundle"), "unrelated").unwrap();
    fs::write(lab.dir("beta/notes/sub/file.md"), "revision two").unwrap();
    lab.success("beta", &["push"]);
    let reset = ["init", "--dangerous-reinit"];
    let rejected = lab.run("alpha", &reset);
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("SYNC_BEFORE_RESET"));
    let old = fs::read_dir(&share)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p != &share.join("mergesync.json") && p != &share.join("other.bundle"))
        .collect::<Vec<_>>();
    assert_eq!(old.len(), 4);
    lab.success("alpha", &["pull"]);
    for flags in [
        &["init", "--force", "--dangerous-reinit"][..],
        &["init", "--dangerous-reinit", "--id", "lab"],
        &[
            "init",
            "--dangerous-reinit",
            "--target",
            share.to_str().unwrap(),
        ],
        &[
            "push", "--force", "--expect", "deadbeef", "--remote", "origin", "--branch", "main",
        ],
    ] {
        assert!(!lab.run("alpha", flags).status.success());
        assert!(old.iter().all(|p| p.exists()));
    }
    lab.success("alpha", &reset);
    assert!(old.iter().all(|p| !p.exists()));
    assert_eq!(fs::read(share.join("other.bundle")).unwrap(), b"unrelated");
    assert_eq!(lab.success("alpha", &["log", "--json"]).trim(), "[]");
    fs::write(lab.dir("beta/notes/ignored.tmp"), "private").unwrap();
    fs::write(lab.dir("beta/untracked.md"), "outside").unwrap();
    let token = warning(&lab);
    lab.success("beta", &["pull", "--force", "--expect", &token]);
    assert_eq!(
        fs::read(lab.dir("beta/notes/ignored.tmp")).unwrap(),
        b"private"
    );
    assert_eq!(fs::read(lab.dir("beta/untracked.md")).unwrap(), b"outside");
    assert!(
        !lab.run("beta", &["push", "--force", "--expect", &token])
            .status
            .success()
    );
    lab.success("alpha", &["push"]);
    lab.success("beta", &["pull"]);
    assert_eq!(
        fs::read(lab.dir("beta/notes/sub/file.md")).unwrap(),
        b"revision two"
    );
}

#[test]
fn approval_defaults_off_and_denied_enrollment_has_no_side_effects() {
    let lab = Lab::new();
    let denied = lab.run("alpha", &["init", "--id", "lab", "--require-uac"]);
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains("AUTHORIZATION_REQUIRED"),
        "{denied:?}"
    );
    assert!(!lab.dir("local-home").exists());
    lab.init();
    assert_eq!(
        lab.success("alpha", &["config", "get", "require_UAC"])
            .trim(),
        "false"
    );
    let before = lab.success("alpha", &["config", "list"]);
    let denied = lab.run("alpha", &["config", "set", "require_UAC", "true"]);
    assert!(String::from_utf8_lossy(&denied.stderr).contains("AUTHORIZATION_REQUIRED"));
    assert_eq!(lab.success("alpha", &["config", "list"]), before);
    assert!(
        !lab.run("alpha", &["config", "set", "require_UAC", "yes"])
            .status
            .success()
    );
    lab.success("alpha", &["push"]);
    assert_eq!(lab.success("alpha", &["config", "list"]), before);
}

#[test]
fn local_config_cannot_claim_os_protection() {
    let lab = Lab::new();
    lab.init();
    let info: Value = serde_json::from_str(&lab.success("alpha", &["doctor", "--json"])).unwrap();
    let file = Path::new(info["config"].as_str().unwrap());
    let mut profile: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    profile["require_UAC"] = Value::Bool(true);
    fs::write(file, serde_json::to_vec(&profile).unwrap()).unwrap();
    let failed = lab.run("alpha", &["push"]);
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("UNTRUSTED_POLICY"),
        "{failed:?}"
    );
    assert_eq!(fs::read_dir(lab.dir("exchange")).unwrap().count(), 1);
}

#[test]
fn help_and_recovery_use_the_primary_command_even_if_ms_is_taken() {
    let lab = Lab::new();
    let help = lab.success("alpha", &["--help"]);
    assert!(help.contains("Git-inspired") && help.contains("optional ms alias"));
    assert!(help.contains("mergesync init --dangerous-reinit"));
    let out = lab.run("alpha", &["push"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("mergesync init"));
}
