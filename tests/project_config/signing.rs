use super::*;
#[path = "signing/access.rs"]
mod access;
fn cmd(lab: &Lab, user: &str, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    serde_json::from_str(&lab.success(user, &args)).unwrap()
}
fn info(lab: &Lab, user: &str) -> Value {
    cmd(lab, user, &["signing", "status"])
}
fn setup() -> Lab {
    let l = Lab::new();
    l.success("alpha", &["init", "--id", "lab", "--root", "notes"]);
    l.success(
        "alpha",
        &[
            "remote",
            "add",
            "origin",
            l.dir("exchange").to_str().unwrap(),
            "--init",
        ],
    );
    assert_eq!(cmd(&l, "alpha", &["sync"])["mode"], "SIGNED_PLAINTEXT");
    l
}
fn add_peer(l: &Lab, a: &Value) {
    l.success("beta", &["init", "--id", "lab", "--root", "notes"]);
    let remote = l.dir("exchange");
    let args = ["remote", "add", "origin", remote.to_str().unwrap()];
    assert!(!l.run("beta", &args).status.success());
    l.success(
        "beta",
        &[
            "signing",
            "join",
            a["archive"].as_str().unwrap(),
            &a["revision"].to_string(),
            a["head"].as_str().unwrap(),
            a["public_key"].as_str().unwrap(),
        ],
    );
    l.success("beta", &args);
    l.success("beta", &["restore"]);
}
#[test]
fn signed_round_trip_rejects_strangers_tampering_rollback_and_downgrade() {
    let l = setup();
    let a = info(&l, "alpha");
    add_peer(&l, &a);
    let b = info(&l, "beta");
    assert_ne!(a["public_key"], b["public_key"]);
    fs::write(l.dir("beta/notes/sub/file.md"), "second").unwrap();
    l.success("beta", &["sync"]);
    let live = l.dir("alpha/notes/sub/file.md");
    assert!(!l.run("alpha", &["pull"]).status.success());
    assert_eq!(fs::read(&live).unwrap(), b"client A");
    l.success(
        "alpha",
        &["signing", "trust", b["public_key"].as_str().unwrap()],
    );
    let file = l.dir("exchange/0000000000000002.json");
    let raw = fs::read(&file).unwrap();
    let mut manifest: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(manifest["schema"], 3);
    assert_eq!(manifest["proof"]["signer"], b["public_key"]);
    manifest["captured_at"] = serde_json::json!("2026-01-01T00:00:00Z");
    fs::write(&file, manifest.to_string()).unwrap();
    for op in ["status", "pull", "sync", "history"] {
        assert!(!l.run("alpha", &[op]).status.success());
    }
    assert_eq!(fs::read(&live).unwrap(), b"client A");
    manifest["schema"] = 2.into();
    manifest["mode"] = "UNSIGNED_PLAINTEXT".into();
    manifest.as_object_mut().unwrap().remove("proof");
    fs::write(&file, manifest.to_string()).unwrap();
    assert!(!l.run("alpha", &["pull"]).status.success());
    fs::write(&file, &raw).unwrap();
    l.success("alpha", &["pull"]);
    assert_eq!(fs::read(&live).unwrap(), b"second");
    fs::remove_file(&file).unwrap();
    assert!(!l.run("alpha", &["sync"]).status.success());
    assert_eq!(fs::read(&live).unwrap(), b"second");
    fs::write(&file, &raw).unwrap();
    assert!(
        !l.run("alpha", &["init", "--dangerous-reinit"])
            .status
            .success()
    );
    assert_eq!(fs::read(file).unwrap(), raw);
}

#[test]
fn missing_publisher_key_stops_with_recovery_guidance() {
    let l = setup();
    let signed = info(&l, "alpha");
    let config = cmd(&l, "alpha", &["config", "list"]);
    let key = Path::new(config["state"].as_str().unwrap())
        .join("signing")
        .join(signed["public_key"].as_str().unwrap())
        .join("publisher.key");
    let offline = key.with_extension("offline");
    fs::rename(&key, &offline).unwrap();
    let note = l.dir("alpha/notes/sub/file.md");
    fs::write(&note, b"preserve").unwrap();
    let out = l.run("alpha", &["sync", "--json"]);
    assert!(!out.status.success());
    let err: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["role"], "signing_key");
    assert_eq!(err["kind"], "NotFound");
    assert!(err["next"].as_str().unwrap().contains("private"));
    assert!(!err.to_string().contains("publisher.key"));
    assert!(!l.dir("exchange/0000000000000002.json").exists());
    assert_eq!(fs::read(&note).unwrap(), b"preserve");
    fs::rename(offline, key).unwrap();
    l.success("alpha", &["sync"]);
    let end = info(&l, "alpha");
    assert_eq!(end["public_key"], signed["public_key"]);
    assert_eq!(end["revision"], 2);
}

#[test]
fn rotation_and_revocation_preserve_only_pinned_history() {
    let l = setup();
    let a = info(&l, "alpha");
    add_peer(&l, &a);
    let old = a["public_key"].as_str().unwrap();
    let head = a["head"].as_str().unwrap();
    let key = cmd(&l, "alpha", &["signing", "rotate", head]);
    let new = key["public_key"].as_str().unwrap();
    assert_ne!(new, old);
    l.success("beta", &["signing", "trust", new]);
    l.success("beta", &["signing", "revoke", old, head]);
    fs::write(l.dir("alpha/notes/next.md"), "ok").unwrap();
    l.success("alpha", &["sync"]);
    l.success("beta", &["pull"]);
    let b = info(&l, "beta");
    l.success(
        "beta",
        &["signing", "revoke", new, b["head"].as_str().unwrap()],
    );
    fs::write(l.dir("alpha/notes/next.md"), "revoked").unwrap();
    l.success("alpha", &["sync"]);
    assert!(!l.run("beta", &["pull"]).status.success());
    assert_eq!(fs::read(l.dir("beta/notes/next.md")).unwrap(), b"ok");
}

#[test]
fn conversion_blocks_an_independent_legacy_writer_before_next_publish() {
    let l = Lab::new();
    l.init();
    l.success("alpha", &["sync"]);
    l.success("beta", &["init", "--id", "lab", "--root", "notes"]);
    let target = l.dir("exchange");
    l.success(
        "beta",
        &["remote", "add", "origin", target.to_str().unwrap()],
    );
    l.success("beta", &["restore"]);
    let h = info(&l, "alpha");
    let enable = ["signing", "enable", h["head"].as_str().unwrap()];
    let marker = target.join("mergesync.json");
    let original = fs::read(&marker).unwrap();
    let record = target.join("0000000000000001.json");
    let prefix = fs::read(&record).unwrap();
    let issued = cmd(&l, "alpha", &enable);
    fs::write(l.dir("beta/notes/next.md"), "stale").unwrap();
    assert!(!l.run("beta", &["sync"]).status.success());
    assert!(!target.join("0000000000000002.json").exists());
    assert_eq!(fs::read(&record).unwrap(), prefix);
    let sealed = fs::read(&marker).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&sealed).unwrap()["mode"],
        "SIGNED_PLAINTEXT"
    );
    // Simulate interruption between the local profile and marker writes.
    fs::write(&marker, original).unwrap();
    assert!(!l.run("alpha", &["sync"]).status.success());
    assert!(
        !l.run("alpha", &["signing", "enable", "stale"])
            .status
            .success()
    );
    assert_eq!(cmd(&l, "alpha", &enable), issued);
    assert_eq!(fs::read(&marker).unwrap(), sealed);
    assert_eq!(info(&l, "alpha"), issued);
    fs::write(l.dir("alpha/notes/new.md"), "signed").unwrap();
    assert_eq!(cmd(&l, "alpha", &["sync"])["revision"], 2);
    assert!(!l.run("alpha", &enable).status.success());
}

#[test]
fn unsigned_history_requires_a_reviewed_transition() {
    let l = Lab::new();
    l.init();
    assert_eq!(cmd(&l, "alpha", &["sync"])["mode"], "UNSIGNED_PLAINTEXT");
    let h = info(&l, "alpha");
    assert!(
        !l.run("alpha", &["signing", "enable", "stale"])
            .status
            .success()
    );
    l.success("alpha", &["signing", "enable", h["head"].as_str().unwrap()]);
    fs::write(l.dir("alpha/notes/new.md"), "signed").unwrap();
    l.success("alpha", &["sync"]);
    let history = cmd(&l, "alpha", &["history"]);
    assert!(history.to_string().contains("UNSIGNED_PLAINTEXT"));
    assert!(history.to_string().contains("SIGNED_PLAINTEXT"));
}

#[cfg(feature = "mcp")]
#[test]
fn signed_mcp_sync_and_pull() {
    let l = setup();
    add_peer(&l, &info(&l, "alpha"));
    let key = info(&l, "beta");
    l.success(
        "alpha",
        &["signing", "trust", key["public_key"].as_str().unwrap()],
    );
    fs::write(l.dir("beta/notes/mcp.md"), "signed").unwrap();
    for (user, tool) in [("beta", "mergesync_sync"), ("alpha", "mergesync_pull")] {
        let messages = mcp::rpc(&l, user, true, &[(tool, serde_json::json!({}))]);
        assert!(!messages[1].to_string().contains("Uses unsigned plaintext"));
        assert_eq!(
            messages[2]["result"]["structuredContent"]["mode"],
            "SIGNED_PLAINTEXT"
        );
    }
    assert_eq!(fs::read(l.dir("alpha/notes/mcp.md")).unwrap(), b"signed");
    let rows = cmd(&l, "alpha", &["history"]);
    assert!(
        rows.to_string()
            .contains(key["public_key"].as_str().unwrap())
    );
}
