use super::*;
use std::collections::BTreeMap;

pub(super) fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(snapshot(&path));
        } else {
            files.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    files
}

fn copy_archive(lab: &Lab, name: &str) {
    fs::create_dir(lab.dir(name)).unwrap();
    for item in fs::read_dir(lab.dir("exchange")).unwrap() {
        let item = item.unwrap();
        fs::copy(item.path(), lab.dir(name).join(item.file_name())).unwrap();
    }
}

fn established() -> Lab {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["sync"]);
    copy_archive(&lab, "copy");
    lab
}

pub(super) fn refused(lab: &Lab, args: &[&str], code: &str) {
    let before = snapshot(lab.0.path());
    let out = lab.run("alpha", args);
    assert_eq!(snapshot(lab.0.path()), before);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(code),
        "{out:?}"
    );
}

#[test]
fn equal_revision_different_content_is_refused_and_exact_copy_previews_cleanly() {
    let lab = established();
    let other = lab.dir("divergent");
    fs::create_dir(&other).unwrap();
    fs::write(lab.dir("beta/notes/different.md"), "different").unwrap();
    lab.success("beta", &["init", "--id", "lab", "--root", "notes"]);
    lab.success(
        "beta",
        &[
            "remote",
            "add",
            "origin",
            other.to_str().unwrap(),
            "--init",
            "--unsigned",
        ],
    );
    lab.success("beta", &["sync"]);
    let manifest = |dir: &str| -> Value {
        serde_json::from_slice(&fs::read(lab.dir(dir).join("0000000000000001.json")).unwrap())
            .unwrap()
    };
    let (a, b) = (manifest("exchange"), manifest("divergent"));
    for key in ["project", "scope", "revision", "previous"] {
        assert_eq!(a[key], b[key]);
    }
    assert_ne!(a["bundle_sha256"], b["bundle_sha256"]);
    eprintln!("source={a} divergent={b}");
    refused(
        &lab,
        &[
            "remote",
            "switch",
            "origin",
            other.to_str().unwrap(),
            "--dry-run",
        ],
        "DIVERGED_HISTORY",
    );
    let before = snapshot(lab.0.path());
    let report = preview(&lab);
    eprintln!("{report}");
    assert_eq!(report["revision"], 1);
    assert_eq!(report["bundle_sha256"], a["bundle_sha256"]);
    assert_eq!(report["expect"].as_str().unwrap().len(), 64);
    assert_eq!(snapshot(lab.0.path()), before);
}

fn preview(lab: &Lab) -> Value {
    serde_json::from_str(&lab.success(
        "alpha",
        &[
            "remote",
            "switch",
            "origin",
            lab.dir("copy").to_str().unwrap(),
            "--dry-run",
            "--json",
        ],
    ))
    .unwrap()
}

pub(super) fn state(lab: &Lab) -> PathBuf {
    let p: Value =
        serde_json::from_str(&lab.success("alpha", &["config", "list", "--json"])).unwrap();
    PathBuf::from(p["state"].as_str().unwrap())
}

#[test]
fn rejects_stale_tokens_pending_work_and_corrupt_content() {
    let lab = established();
    let dst = lab.dir("copy");
    let cmd = ["remote", "switch", "origin", dst.to_str().unwrap()];
    let dry = [&cmd[..], &["--dry-run"]].concat();
    let report = preview(&lab);
    let execute = [&cmd[..], &["--expect", report["expect"].as_str().unwrap()]].concat();
    for extra in [
        vec![],
        vec!["--dry-run", "--expect", "x"],
        vec!["--init", "--dry-run"],
        vec!["--force", "--expect", "x"],
    ] {
        assert_eq!(
            lab.run("alpha", &[&cmd[..], &extra].concat()).status.code(),
            Some(2)
        );
    }
    let path = state(&lab).join("journal.json");
    let mut journal: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let bytes = fs::read(&path).unwrap();
    for (field, value) in [
        (
            "pending",
            serde_json::json!([{"commit":journal["base"],"events":[],"reviewed":null}]),
        ),
        ("conflict", journal["base"].clone()),
        (
            "applying",
            serde_json::json!({"revision":1,"commit":journal["base"],"receipt":journal["receipt"]}),
        ),
        ("recheck", Value::from(1)),
    ] {
        let old = journal[field].take();
        journal[field] = value;
        fs::write(&path, serde_json::to_vec(&journal).unwrap()).unwrap();
        refused(&lab, &execute, "PENDING_WORK");
        journal[field] = old;
    }
    fs::write(path, bytes).unwrap();
    fs::write(lab.dir("alpha/notes/new.md"), "unpublished").unwrap();
    refused(&lab, &execute, "LOCAL_CHANGES");
    fs::remove_file(lab.dir("alpha/notes/new.md")).unwrap();
    lab.success("alpha", &["config", "set", "format", "json"]);
    refused(&lab, &execute, "TARGET_CHANGED");
    fs::write(
        dst.join(format!(
            "{}.bundle",
            report["bundle_sha256"].as_str().unwrap()
        )),
        "damaged",
    )
    .unwrap();
    refused(&lab, &dry, "INVALID_HISTORY");
}

#[test]
fn rejects_invalid_destinations_and_changed_source() {
    let lab = established();
    let report = preview(&lab);
    let check = |name: &str, code: &str| {
        refused(
            &lab,
            &[
                "remote",
                "switch",
                "origin",
                lab.dir(name).to_str().unwrap(),
                "--dry-run",
            ],
            code,
        )
    };
    check("exchange", "UNSAFE_PATH");
    check("alpha/notes", "UNSAFE_PATH");
    check("absent", "IO_ERROR");
    check("older-state", "IO_ERROR");
    let marker = lab.dir("older-state/mergesync.json");
    fs::copy(lab.dir("exchange/mergesync.json"), &marker).unwrap();
    check("older-state", "DIVERGED_HISTORY");
    fs::write(
        marker,
        r#"{"schema":1,"mode":"UNSIGNED_PLAINTEXT","project":"foreign"}"#,
    )
    .unwrap();
    check("older-state", "WRONG_TARGET");
    let item = lab.dir("copy/0000000000000001.json");
    let bytes = fs::read(&item).unwrap();
    let mut v: Value = serde_json::from_slice(&bytes).unwrap();
    v["scope"] = Value::from("other");
    fs::write(&item, serde_json::to_vec(&v).unwrap()).unwrap();
    check("copy", "SCOPE_CHANGED");
    fs::write(&item, bytes).unwrap();
    copy_archive(&lab, "other");
    refused(
        &lab,
        &[
            "remote",
            "switch",
            "origin",
            lab.dir("other").to_str().unwrap(),
            "--expect",
            report["expect"].as_str().unwrap(),
        ],
        "TARGET_CHANGED",
    );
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
    fs::write(lab.dir("beta/notes/new.md"), "ahead").unwrap();
    lab.success("beta", &["sync"]);
    check("copy", "DIVERGED_HISTORY");
    copy_archive(&lab, "newer");
    lab.success("beta", &["init", "--dangerous-reinit"]);
    check("newer", "DIVERGED_HISTORY");
}

#[test]
fn peer_switch_preserves_history_and_followup_sync_uses_only_new_target() {
    let lab = established();
    let target = lab.dir("copy");
    let path = target.to_str().unwrap();
    let preview = preview(&lab);
    lab.success(
        "beta",
        &["init", "--id", "lab", "--root", "notes", "--target", path],
    );
    lab.success("beta", &["pull"]);
    fs::write(lab.dir("beta/notes/next.md"), "peer").unwrap();
    lab.success("beta", &["sync"]);
    refused(
        &lab,
        &[
            "remote",
            "switch",
            "origin",
            path,
            "--expect",
            preview["expect"].as_str().unwrap(),
        ],
        "TARGET_CHANGED",
    );
    let updated = self::preview(&lab);
    let cmd = [
        "remote",
        "switch",
        "origin",
        path,
        "--expect",
        updated["expect"].as_str().unwrap(),
    ];
    let old = snapshot(&lab.dir("exchange"));
    let new = snapshot(&target);
    let project = snapshot(&lab.dir("alpha"));
    let journal = state(&lab).join("journal.json");
    let saved = fs::read(&journal).unwrap();
    let result = lab.success("alpha", &cmd);
    eprintln!("activated {result}");
    assert_eq!(fs::read(&journal).unwrap(), saved);
    assert_eq!(snapshot(&target), new);
    assert_eq!(snapshot(&lab.dir("alpha")), project);
    assert!(lab.success("alpha", &["remote", "list"]).contains(path));
    lab.success("alpha", &cmd);
    assert!(lab.success("alpha", &["sync"]).contains("revision=2"));
    assert_eq!(fs::read(lab.dir("alpha/notes/next.md")).unwrap(), b"peer");
    fs::write(lab.dir("alpha/notes/final.md"), "three").unwrap();
    assert!(lab.success("alpha", &["sync"]).contains("revision=3"));
    assert!(target.join("0000000000000003.json").exists());
    assert_eq!(snapshot(&lab.dir("exchange")), old);
}

#[test]
fn replacing_a_directory_with_an_identical_copy_invalidates_the_token() {
    let lab = established();
    let review = preview(&lab);
    let dst = lab.dir("copy");
    fs::rename(&dst, lab.dir("original-copy")).unwrap();
    copy_archive(&lab, "copy");
    refused(
        &lab,
        &[
            "remote",
            "switch",
            "origin",
            dst.to_str().unwrap(),
            "--expect",
            review["expect"].as_str().unwrap(),
        ],
        "TARGET_CHANGED",
    );
}

#[cfg(unix)]
#[test]
fn preview_requires_write_access_without_creating_a_probe() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid has no arguments or preconditions.
    if unsafe { libc::geteuid() } == 0 {
        // Root may create files regardless of these mode bits.
        return;
    }
    let lab = established();
    let dst = lab.dir("copy");
    let original = fs::metadata(&dst).unwrap().permissions();
    fs::set_permissions(&dst, fs::Permissions::from_mode(0o555)).unwrap();
    let out = lab.run(
        "alpha",
        &[
            "remote",
            "switch",
            "origin",
            dst.to_str().unwrap(),
            "--dry-run",
        ],
    );
    fs::set_permissions(&dst, original).unwrap();
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("IO_ERROR"),
        "{out:?}"
    );
}

#[test]
fn retry_before_and_after_atomic_replace_requires_matching_evidence() {
    let lab = established();
    let review = preview(&lab);
    let token = review["expect"].as_str().unwrap();
    let target = lab.dir("copy");
    let cmd = [
        "remote",
        "switch",
        "origin",
        target.to_str().unwrap(),
        "--expect",
        token,
    ];
    let state = state(&lab);
    let pending = state.join("switch.pending");
    let config = state.parent().unwrap().join("config.json");
    let original = fs::read(&config).unwrap();
    let journal = fs::read(state.join("journal.json")).unwrap();
    lab.success("alpha", &cmd);
    let switched = fs::read(&config).unwrap();
    let backup = state.join(format!("switch-{token}.json"));
    let saved: Value = serde_json::from_slice(&fs::read(&backup).unwrap()).unwrap();
    assert_eq!(
        saved["original"],
        serde_json::from_slice::<Value>(&original).unwrap()
    );
    assert_eq!(
        saved["journal"],
        serde_json::from_slice::<Value>(&journal).unwrap()
    );

    // Reconstruct each durable crash boundary and launch fresh processes.
    fs::write(&config, &original).unwrap();
    fs::write(&pending, token).unwrap();
    let retained = state.join("retained.json");
    fs::rename(&backup, &retained).unwrap();
    refused(&lab, &cmd, "SWITCH_PENDING");
    fs::rename(retained, &backup).unwrap();
    for binding in [&original, &switched] {
        fs::write(&config, binding).unwrap();
        fs::write(&pending, token).unwrap();
        refused(&lab, &["sync"], "SWITCH_PENDING");
        refused(&lab, &["remote", "remove", "origin"], "SWITCH_PENDING");
        refused(
            &lab,
            &[&cmd[..5], &["0".repeat(64).as_str()]].concat(),
            "SWITCH_PENDING",
        );
        #[cfg(feature = "mcp")]
        {
            let before = snapshot(lab.0.path());
            let replies = super::mcp::rpc(
                &lab,
                "alpha",
                true,
                &[
                    ("mergesync_remote_switch", serde_json::json!({})),
                    (
                        "mergesync_sync",
                        serde_json::json!({"expect":token,"target":target}),
                    ),
                    ("mergesync_sync", serde_json::json!({})),
                ],
            );
            assert_eq!(replies[2]["error"]["code"], -32602);
            assert_eq!(replies[3]["error"]["code"], -32602);
            assert!(replies[4].to_string().contains("SWITCH_PENDING"));
            assert!(!format!("{replies:?}").contains(token));
            assert_eq!(before, snapshot(lab.0.path()));
        }
        lab.success("alpha", &cmd);
        assert_eq!(fs::read(&config).unwrap(), switched);
        assert!(!pending.exists());
        assert_eq!(fs::read(state.join("journal.json")).unwrap(), journal);
    }
    fs::write(lab.dir("alpha/notes/changed.md"), "new edit").unwrap();
    refused(&lab, &cmd, "LOCAL_CHANGES");
}

#[test]
fn switch_cannot_use_an_untrusted_policy_or_a_busy_client() {
    let lab = established();
    let state = state(&lab);
    let preview = preview(&lab);
    let dst = lab.dir("copy");
    let cmd = [
        "remote",
        "switch",
        "origin",
        dst.to_str().unwrap(),
        "--expect",
        preview["expect"].as_str().unwrap(),
    ];
    let lock = fs::File::options()
        .write(true)
        .open(state.join("client.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let out = lab.run("alpha", &cmd);
    assert!(String::from_utf8_lossy(&out.stderr).contains("CLIENT_BUSY"));
    let edit = lab.run("alpha", &["config", "set", "format", "json"]);
    assert!(String::from_utf8_lossy(&edit.stderr).contains("CLIENT_BUSY"));
    let dry = lab.run("alpha", &[&cmd[..4], &["--dry-run"]].concat());
    assert!(String::from_utf8_lossy(&dry.stderr).contains("CLIENT_BUSY"));
    drop(lock);
    let config = state.parent().unwrap().join("config.json");
    let mut profile: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    profile["require_UAC"] = Value::Bool(true);
    fs::write(config, serde_json::to_vec(&profile).unwrap()).unwrap();
    refused(&lab, &cmd, "UNTRUSTED_POLICY");
}

#[test]
fn link_in_destination_path_is_rejected() {
    let lab = established();
    let link = lab.dir("alias");
    fs::create_dir(lab.dir("parent")).unwrap();
    fs::rename(lab.dir("copy"), lab.dir("parent/copy")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(lab.dir("parent"), &link).unwrap();
    #[cfg(windows)]
    assert!(
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(lab.dir("parent"))
            .output()
            .unwrap()
            .status
            .success()
    );
    let out = lab.run(
        "alpha",
        &[
            "remote",
            "switch",
            "origin",
            link.join("copy").to_str().unwrap(),
            "--dry-run",
        ],
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("UNSAFE_PATH"),
        "{out:?}"
    );
}
