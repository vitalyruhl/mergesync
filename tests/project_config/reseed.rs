use super::{
    migrate::preview,
    switch::{refused, snapshot, state},
    *,
};

fn usage(lab: &Lab, cmd: &[&str]) {
    let before = snapshot(lab.0.path());
    assert_eq!(lab.run("alpha", cmd).status.code(), Some(2));
    assert_eq!(snapshot(lab.0.path()), before);
}

#[test]
fn offline_reseed_reviews_live_bytes_without_replaying_pending_history() {
    let lab = pair();
    let dst = lab.dir("older-state");
    let path = dst.to_str().unwrap();
    let old = state(&lab);
    let source = lab.dir("exchange");
    fs::rename(&source, lab.dir("offline")).unwrap();
    let file = lab.dir("alpha/notes/sub/file.md");
    fs::write(&file, b"queued").unwrap();
    assert!(!lab.run("alpha", &["sync"]).status.success());
    fs::write(&file, b"reviewed").unwrap();
    let preserved = snapshot(&old);
    let plan = preview(&lab, "reseed", &dst);
    assert_eq!(plan["pending"], 1);
    assert_eq!(plan["count"], 1);
    assert!(plan["files"]["notes/sub/file.md"].is_string());
    let token = plan["expect"].as_str().unwrap();
    let cmd = [
        "remote",
        "reseed",
        "origin",
        path,
        "--dangerous-reseed",
        "--expect",
        token,
    ];
    usage(&lab, &cmd[..5]);
    usage(
        &lab,
        &["remote", "reseed", "origin", path, "--expect", token],
    );
    fs::write(&file, b"changed").unwrap();
    refused(&lab, &cmd, "TARGET_CHANGED");
    fs::write(&file, b"reviewed").unwrap();
    lab.success("alpha", &cmd);
    lab.success("alpha", &cmd);
    assert!(!source.exists());
    for (p, b) in preserved {
        assert_eq!(fs::read(p).unwrap(), b);
    }
    let fresh = state(&lab);
    assert_ne!(fresh, old);
    let j: Value = serde_json::from_slice(&fs::read(fresh.join("journal.json")).unwrap()).unwrap();
    assert_eq!(j["applied"], 1);
    assert_eq!(j["pending"], serde_json::json!([]));
    assert!(j["generation"]["lineage"].is_string());
    lab.success("alpha", &["sync"]);
    assert_eq!(snapshot(&dst).len(), 3);
    fs::rename(lab.dir("offline"), &source).unwrap();
    let peer = lab.run("beta", &["remote", "switch", "origin", path, "--dry-run"]);
    assert!(
        String::from_utf8_lossy(&peer.stderr).contains("DIVERGED_HISTORY"),
        "{peer:?}"
    );
    fs::create_dir_all(lab.dir("fresh/.git")).unwrap();
    fs::create_dir(lab.dir("fresh/notes")).unwrap();
    fs::write(lab.dir("fresh/.syncignore"), b"*.tmp\n").unwrap();
    lab.success(
        "fresh",
        &["init", "--id", "lab", "--root", "notes", "--target", path],
    );
    #[cfg(feature = "mcp")]
    {
        let r = super::mcp::rpc(
            &lab,
            "fresh",
            true,
            &[
                ("mergesync_remote_reseed", serde_json::json!({})),
                ("mergesync_remote_migrate", serde_json::json!({})),
                ("mergesync_sync", serde_json::json!({})),
            ],
        );
        assert_eq!(r[2]["error"]["code"], -32602);
        assert_eq!(r[3]["error"]["code"], -32602);
        assert!(r[4].to_string().contains("CLI_REQUIRED"), "{r:?}");
    }
    lab.success("fresh", &["pull"]);
    assert_eq!(
        fs::read(lab.dir("fresh/notes/sub/file.md")).unwrap(),
        b"reviewed"
    );
}

#[test]
fn reseed_rejects_empty_roots_and_unrelated_destination() {
    let lab = pair();
    let dst = lab.dir("older-state");
    let args = [
        "remote",
        "reseed",
        "origin",
        dst.to_str().unwrap(),
        "--dry-run",
    ];
    fs::write(dst.join("unknown"), b"keep").unwrap();
    refused(&lab, &args, "TARGET_NOT_EMPTY");
    fs::remove_file(lab.dir("alpha/notes/sub/file.md")).unwrap();
    refused(&lab, &args, "INCOMPLETE_SELECTION");
}

#[test]
fn interrupted_reseed_requires_exact_retry_before_activation() {
    let lab = pair();
    let dst = lab.dir("older-state");
    let old = state(&lab);
    let config = old.parent().unwrap().join("config.json");
    let original = fs::read(&config).unwrap();
    let plan = preview(&lab, "reseed", &dst);
    let token = plan["expect"].as_str().unwrap();
    let cmd = [
        "remote",
        "reseed",
        "origin",
        dst.to_str().unwrap(),
        "--dangerous-reseed",
        "--expect",
        token,
    ];
    lab.success("alpha", &cmd);
    let committed = snapshot(&dst);
    fs::write(config, original).unwrap();
    fs::remove_file(dst.join("mergesync.json")).unwrap();
    refused(&lab, &["sync"], "RESEED_PENDING");
    usage(&lab, &cmd[..4]);
    fs::write(dst.join("unknown"), b"keep").unwrap();
    refused(&lab, &cmd, "TARGET_CHANGED");
    fs::remove_file(dst.join("unknown")).unwrap();
    lab.success("alpha", &cmd);
    assert_eq!(snapshot(&dst), committed);
    assert_ne!(state(&lab), old);
}

#[test]
fn restart_cannot_adopt_a_different_lineage() {
    let lab = pair();
    let dst = lab.dir("older-state");
    let token = preview(&lab, "reseed", &dst);
    lab.success(
        "alpha",
        &[
            "remote",
            "reseed",
            "origin",
            dst.to_str().unwrap(),
            "--dangerous-reseed",
            "--expect",
            token["expect"].as_str().unwrap(),
        ],
    );
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    lab.success("alpha", &["sync"]);
    lab.success("beta", &["remote", "remove", "origin"]);
    lab.success("beta", &["remote", "add", "origin", dst.to_str().unwrap()]);
    for args in [
        vec!["sync"],
        vec!["pull", "--force", "--expect", "000000000000000000000000"],
    ] {
        let before = snapshot(lab.0.path());
        let out = lab.run("beta", &args);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("DIVERGED_HISTORY"),
            "{out:?}"
        );
        assert_eq!(snapshot(lab.0.path()), before);
    }
}
