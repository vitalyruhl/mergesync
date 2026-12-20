use super::*;

fn json(l: &Lab, user: &str, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    serde_json::from_str(&l.success(user, &args)).unwrap()
}

fn key(l: &Lab, user: &str) -> String {
    l.success(user, &["init", "--id", "private-lab", "--root", "notes"]);
    let result = json(l, user, &["encryption", "keygen"]);
    assert!(!result.to_string().contains("SECRET"));
    result["recipient"].as_str().unwrap().to_string()
}

fn fixture(signed: bool) -> (Lab, Value) {
    let l = Lab::new();
    fs::create_dir_all(l.dir("recovery/notes")).unwrap();
    fs::write(l.dir("recovery/.syncignore"), b"*.tmp\n").unwrap();
    let recipients = ["alpha", "beta", "recovery"].map(|u| key(&l, u));
    fs::write(l.dir("group.txt"), recipients.join("\n")).unwrap();
    let cfg = json(&l, "alpha", &["encryption", "configure", "../group.txt"]);
    let group = cfg["group"].as_str().unwrap();
    for u in ["beta", "recovery"] {
        json(&l, u, &["encryption", "configure", "../group.txt", group]);
    }
    let mut args = vec!["remote", "add", "origin", "../exchange", "--init"];
    let remote = l.dir("exchange");
    args[3] = remote.to_str().unwrap();
    if !signed {
        args.push("--unsigned");
    }
    l.success("alpha", &args);
    let st = json(&l, "alpha", &["sync"]);
    let mode = if signed {
        "SIGNED_ENCRYPTED"
    } else {
        "UNSIGNED_ENCRYPTED"
    };
    assert_eq!(st["mode"], mode);
    assert_eq!(st["remote"], "VERIFIED");
    let info = json(&l, "alpha", &["signing", "status"]);
    assert_eq!(info["mode"], mode);
    (l, info)
}

fn connect(l: &Lab, user: &str, info: &Value) {
    if let Some(archive) = info["archive"].as_str() {
        l.success(
            user,
            &[
                "signing",
                "join",
                archive,
                &info["revision"].to_string(),
                info["head"].as_str().unwrap(),
                info["public_key"].as_str().unwrap(),
            ],
        );
    }
    l.success(
        user,
        &[
            "remote",
            "add",
            "origin",
            l.dir("exchange").to_str().unwrap(),
        ],
    );
}

#[test]
fn encrypted_archives_hide_metadata_and_recover_with_independent_keys() {
    for signed in [true, false] {
        let (l, info) = fixture(signed);
        for f in fs::read_dir(l.dir("exchange")).unwrap() {
            let bytes = fs::read(f.unwrap().path()).unwrap();
            assert!(bytes.starts_with(b"age-encryption.org/v1\n"));
            for marker in [
                "private-lab",
                "client A",
                "notes/sub/file.md",
                "\"signer\"",
                "AGE-SECRET",
            ] {
                assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()));
            }
        }
        connect(&l, "beta", &info);
        l.success("beta", &["restore"]);
        assert_eq!(
            fs::read(l.dir("beta/notes/sub/file.md")).unwrap(),
            b"client A"
        );
        fs::write(l.dir("alpha/notes/sub/file.md"), b"second\x00rev").unwrap();
        l.success("alpha", &["push"]);
        l.success("beta", &["pull"]);
        assert_eq!(
            fs::read(l.dir("beta/notes/sub/file.md")).unwrap(),
            b"second\x00rev"
        );
        let at_two = json(&l, "beta", &["signing", "status"]);
        let history = json(&l, "beta", &["history"]);
        assert_eq!(history[0]["mode"], info["mode"]);
        fs::rename(l.dir("alpha"), l.dir("offline")).unwrap();
        connect(&l, "recovery", &at_two);
        l.success("recovery", &["restore", "--revision", "1"]);
        assert_eq!(
            fs::read(l.dir("recovery/notes/sub/file.md")).unwrap(),
            b"client A"
        );
        l.success("recovery", &["pull"]);
        assert_eq!(
            fs::read(l.dir("recovery/notes/sub/file.md")).unwrap(),
            b"second\x00rev"
        );
    }
}

#[test]
fn encrypted_reader_rejects_modified_commit_marker_bundle_and_manifest() {
    let (l, info) = fixture(true);
    connect(&l, "beta", &info);
    for f in fs::read_dir(l.dir("exchange")).unwrap() {
        let path = f.unwrap().path();
        let data = fs::read(&path).unwrap();
        let mut bad = data.clone();
        *bad.last_mut().unwrap() ^= 1;
        fs::write(&path, bad).unwrap();
        assert!(!l.run("beta", &["pull"]).status.success());
        assert!(!l.dir("beta/notes/sub/file.md").exists());
        fs::write(path, data).unwrap();
    }
    assert!(!l.run("alpha", &["init", "--force"]).status.success());
    assert!(
        !l.run("alpha", &["encryption", "configure", "../group.txt"])
            .status
            .success()
    );
    l.success("beta", &["pull"]);
}

#[cfg(feature = "mcp")]
#[test]
fn encrypted_mcp_reports_the_configured_mode_on_success_and_failure() {
    for signed in [true, false] {
        let (l, info) = fixture(signed);
        connect(&l, "beta", &info);
        let pull = mcp::rpc(
            &l,
            "beta",
            true,
            &[("mergesync_pull", serde_json::json!({}))],
        );
        assert!(
            pull[0]["result"]["instructions"]
                .as_str()
                .unwrap()
                .to_lowercase()
                .contains("encrypted")
        );
        assert_eq!(pull[2]["result"]["structuredContent"]["mode"], info["mode"]);
        fs::write(l.dir("alpha/notes/mcp.md"), "second").unwrap();
        let publish = mcp::rpc(
            &l,
            "alpha",
            true,
            &[("mergesync_sync", serde_json::json!({}))],
        );
        assert_eq!(
            publish[2]["result"]["structuredContent"]["mode"],
            info["mode"]
        );
        let marker = l.dir("exchange/mergesync.json");
        fs::write(marker, b"{}").unwrap();
        let error = mcp::rpc(
            &l,
            "beta",
            false,
            &[("mergesync_status", serde_json::json!({}))],
        );
        assert_eq!(error[2]["result"]["isError"], true);
        let msg: Value =
            serde_json::from_str(error[2]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(msg["mode"], info["mode"]);
        assert!(!l.dir("beta/notes/mcp.md").exists());
    }
}

#[test]
fn mismatched_encryption_group_or_mode_cannot_attach_or_publish() {
    let l = Lab::new();
    let keys = [key(&l, "alpha"), key(&l, "beta")];
    fs::write(l.dir("group.txt"), keys.join("\n")).unwrap();
    for user in ["alpha", "beta"] {
        json(&l, user, &["encryption", "configure", "../group.txt"]);
    }
    let target = l.dir("exchange");
    let add = ["remote", "add", "origin", target.to_str().unwrap()];
    let mut init = add.to_vec();
    init.extend(["--init", "--unsigned"]);
    l.success("alpha", &init);
    l.success("alpha", &["sync"]);
    let err = l.run("beta", &add);
    assert!(!err.status.success());
    assert!(String::from_utf8_lossy(&err.stderr).contains("ENCRYPTION_TARGET_MISMATCH"));
    let plain = l.dir("plain/.git");
    fs::create_dir_all(plain).unwrap();
    fs::create_dir(l.dir("plain/notes")).unwrap();
    fs::write(l.dir("plain/.syncignore"), b"*.tmp\n").unwrap();
    l.success("plain", &["init", "--id", "private-lab", "--root", "notes"]);
    assert!(!l.run("plain", &add).status.success());
    assert!(!l.run("plain", &["sync"]).status.success());
    assert!(
        !l.run("alpha", &["init", "--dangerous-reinit"])
            .status
            .success()
    );
    assert_eq!(json(&l, "alpha", &["history"]).as_array().unwrap().len(), 1);
}

#[test]
fn offline_encrypted_snapshots_keep_their_bytes_and_order_across_restarts() {
    let (l, _) = fixture(true);
    let file = l.dir("alpha/notes/sub/file.md");
    fs::rename(l.dir("exchange"), l.dir("offline")).unwrap();
    for (contents, pending) in [("queued A", 1), ("queued B", 2)] {
        fs::write(&file, contents).unwrap();
        assert!(!l.run("alpha", &["sync"]).status.success());
        assert_eq!(json(&l, "alpha", &["status"])["pending"], pending);
    }
    fs::write(&file, "current C").unwrap();
    fs::rename(l.dir("offline"), l.dir("exchange")).unwrap();
    let done = json(&l, "alpha", &["sync"]);
    assert_eq!(done["pending"], 0);
    assert_eq!(done["revision"], 4);
    for (revision, expected) in [("2", "queued A"), ("3", "queued B"), ("4", "current C")] {
        let out = l.dir(&format!("inspect-{revision}"));
        l.success(
            "alpha",
            &[
                "restore",
                "--revision",
                revision,
                "--to",
                out.to_str().unwrap(),
            ],
        );
        assert_eq!(
            fs::read(out.join("notes/sub/file.md")).unwrap(),
            expected.as_bytes()
        );
    }
    assert_eq!(fs::read(file).unwrap(), b"current C");
}

#[test]
fn encrypted_history_rejects_replay_below_the_pinned_checkpoint() {
    let (l, info) = fixture(true);
    connect(&l, "beta", &info);
    l.success("beta", &["restore"]);
    fs::write(l.dir("alpha/notes/sub/file.md"), b"new").unwrap();
    l.success("alpha", &["push"]);
    l.success("beta", &["pull"]);
    fs::rename(
        l.dir("exchange/0000000000000002.json"),
        l.dir("offline-manifest"),
    )
    .unwrap();
    assert!(!l.run("beta", &["sync"]).status.success());
    assert_eq!(fs::read(l.dir("beta/notes/sub/file.md")).unwrap(), b"new");
    assert!(!l.dir("exchange/0000000000000002.json").exists());
}

#[test]
fn incomplete_encryption_setup_cannot_initialize_plaintext() {
    let l = Lab::new();
    key(&l, "alpha");
    let target = l.dir("exchange");
    let args = [
        "remote",
        "add",
        "origin",
        target.to_str().unwrap(),
        "--init",
    ];
    for unsigned in [true, false] {
        let mut argv = args.to_vec();
        if unsigned {
            argv.push("--unsigned");
        }
        let out = l.run("alpha", &argv);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("ENCRYPTION_SETUP_INCOMPLETE"));
        assert!(!target.join("mergesync.json").exists());
    }
}

#[test]
fn missing_local_key_or_wrong_recipient_cannot_publish_or_replace_an_identity() {
    let l = Lab::new();
    let a = key(&l, "alpha");
    let b = key(&l, "beta");
    fs::write(l.dir("group.txt"), &a).unwrap();
    assert!(
        !l.run("beta", &["encryption", "configure", "../group.txt"])
            .status
            .success()
    );
    assert!(
        l.run("alpha", &["encryption", "configure", "../group.txt"])
            .status
            .success()
    );
    assert!(!l.run("beta", &["encryption", "keygen"]).status.success());
    assert_eq!(json(&l, "beta", &["encryption", "status"])["recipient"], b);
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
    let cfg = json(&l, "alpha", &["config", "list"]);
    let file = Path::new(cfg["state"].as_str().unwrap())
        .parent()
        .unwrap()
        .join("encryption/identity.agekey");
    fs::rename(&file, file.with_extension("away")).unwrap();
    let out = l.run("alpha", &["sync"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ENCRYPTION_KEY_UNAVAILABLE"));
    assert_eq!(fs::read_dir(l.dir("exchange")).unwrap().count(), 1);
    assert_eq!(
        fs::read(l.dir("alpha/notes/sub/file.md")).unwrap(),
        b"client A"
    );
}
