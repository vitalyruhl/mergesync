use super::*;

#[test]
fn migration_protects_the_verified_tip_before_the_first_restore() {
    for signed in [true, false] {
        let l = Lab::new();
        init(&l, "alpha");
        start(&l, signed);
        init(&l, "beta");
        encrypted(&l, "beta", &[]);
        let review = migrate(&l, "alpha", "beta", "older-state");
        let second = l.dir("older-state/0000000000000002.json");
        let original = fs::read(&second).unwrap();
        fs::remove_file(&second).unwrap();
        for operation in ["restore", "history", "sync"] {
            let out = l.run("beta", &[operation]);
            assert!(!out.status.success(), "{signed} {operation}: {out:?}");
            let code = if signed {
                "SIGNING_ROLLBACK"
            } else {
                "DIVERGED_HISTORY"
            };
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(code),
                "{out:?}"
            );
            assert!(!l.dir("beta/notes/sub/file.md").exists());
            assert!(!second.exists());
        }
        fs::write(&second, original).unwrap();
        l.success("beta", &["restore", "--revision", "1"]);
        l.success("beta", &["pull"]);
        assert_eq!(
            cmd(&l, "beta", &["signing", "status"])["head"],
            review["head"]
        );
    }
}

#[test]
fn migration_rejects_an_unusable_destination_state_before_publication() {
    let l = Lab::new();
    init(&l, "alpha");
    start(&l, true);
    init(&l, "beta");
    encrypted(&l, "beta", &[]);
    let state = beta_state(&l);
    let plan = transition(&l, "alpha", "beta", "older-state", &["--dry-run"]);
    fs::create_dir(state.join("history.git")).unwrap();
    let out = l.run(
        "beta",
        &[
            "encryption",
            "migrate",
            l.dir("alpha").to_str().unwrap(),
            l.dir("older-state").to_str().unwrap(),
            "--expect",
            plan["expect"].as_str().unwrap(),
        ],
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("STATE_NOT_EMPTY"),
        "{out:?}"
    );
    assert_eq!(fs::read_dir(l.dir("older-state")).unwrap().count(), 0);
    assert!(state.join("history.git").is_dir());
}

#[test]
fn failed_reuse_preserves_a_fresh_profile() {
    let l = Lab::new();
    init(&l, "alpha");
    init(&l, "beta");
    assert!(
        !l.run(
            "beta",
            &["encryption", "reuse", l.dir("alpha").to_str().unwrap()]
        )
        .status
        .success()
    );
    assert_eq!(cmd(&l, "beta", &["encryption", "status"])["pending"], false);
}

fn unsigned_plaintext_successor(l: &Lab) {
    init(l, "alpha");
    encrypted(l, "alpha", &[]);
    start(l, false);
    init(l, "beta");
    let plan = transition(l, "alpha", "beta", "older-state", &["--dry-run"]);
    transition(
        l,
        "alpha",
        "beta",
        "older-state",
        &[
            "--dangerous-plaintext",
            "--expect",
            plan["expect"].as_str().unwrap(),
        ],
    );
}

#[test]
fn reseeding_a_plaintext_successor_anchors_the_new_lineage() {
    let l = Lab::new();
    unsigned_plaintext_successor(&l);
    l.success("beta", &["restore", "--revision", "2"]);
    let previous = snapshot(&l.dir("older-state"));
    let old = beta_state(&l);
    let binding = old.parent().unwrap().join("config.json");
    let before: Value = serde_json::from_slice(&fs::read(&binding).unwrap()).unwrap();
    assert_eq!(before["unsigned_origin"][0], 2);
    let dst = l.dir("seeded");
    fs::create_dir(&dst).unwrap();
    let path = dst.to_str().unwrap();
    let plan = cmd(
        &l,
        "beta",
        &["remote", "reseed", "origin", path, "--dry-run"],
    );
    assert_eq!(plan["applied"], 2);
    let args = [
        "remote",
        "reseed",
        "origin",
        path,
        "--dangerous-reseed",
        "--expect",
        plan["expect"].as_str().unwrap(),
    ];
    assert_eq!(cmd(&l, "beta", &args)["activated"], true);
    l.success("beta", &["status"]);
    l.success("beta", &["sync"]);
    assert_eq!(cmd(&l, "beta", &args)["activated"], true);
    let current = beta_state(&l);
    let after: Value = serde_json::from_slice(&fs::read(&binding).unwrap()).unwrap();
    let journal: Value =
        serde_json::from_slice(&fs::read(current.join("journal.json")).unwrap()).unwrap();
    let review: Value =
        serde_json::from_slice(&fs::read(current.join("reseed.json")).unwrap()).unwrap();
    assert_eq!(
        after["unsigned_origin"],
        serde_json::json!([1, journal["receipt"]])
    );
    assert_eq!(
        review["original"]["unsigned_origin"],
        before["unsigned_origin"]
    );
    assert_eq!(snapshot(&l.dir("older-state")), previous);
    assert_eq!(cmd(&l, "beta", &["history"]).as_array().unwrap().len(), 1);
    assert_eq!(
        fs::read(l.dir("beta/notes/sub/file.md")).unwrap(),
        b"second\x00revision"
    );
}

fn beta_state(l: &Lab) -> PathBuf {
    PathBuf::from(
        cmd(l, "beta", &["config", "list"])["state"]
            .as_str()
            .unwrap(),
    )
}

#[test]
fn migration_keeps_temporary_repositories_out_of_the_fresh_state() {
    let l = Lab::new();
    init(&l, "alpha");
    start(&l, true);
    init(&l, "beta");
    encrypted(&l, "beta", &[]);
    let state = beta_state(&l);
    let plan = transition(&l, "alpha", "beta", "older-state", &["--dry-run"]);
    // At any interruption the state must still pass the fresh-state check
    // for a retry, even if a temporary Git repository survives the process.
    std::thread::scope(|scope| {
        let job = scope.spawn(|| {
            transition(
                &l,
                "alpha",
                "beta",
                "older-state",
                &["--expect", plan["expect"].as_str().unwrap()],
            )
        });
        while !job.is_finished() {
            for entry in fs::read_dir(&state).unwrap() {
                let name = entry.unwrap().file_name();
                assert!(name == "client.lock" || name == "signing", "{name:?}");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    });
}

#[test]
fn signed_plaintext_migration_audits_the_activated_policy() {
    let l = Lab::new();
    init(&l, "alpha");
    encrypted(&l, "alpha", &[]);
    start(&l, true);
    init(&l, "beta");
    let plan = transition(&l, "alpha", "beta", "older-state", &["--dry-run"]);
    assert_eq!(cmd(&l, "beta", &["audit"])["events"], serde_json::json!([]));
    transition(
        &l,
        "alpha",
        "beta",
        "older-state",
        &[
            "--dangerous-plaintext",
            "--expect",
            plan["expect"].as_str().unwrap(),
        ],
    );
    let audit = cmd(&l, "beta", &["audit"]);
    let events = audit["events"].as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["operation"], "encryption.migrate");
    assert!(events[0]["before"].is_null());
    let signing = cmd(&l, "beta", &["signing", "status"]);
    assert_eq!(events[0]["after"]["archive"], signing["archive"]);
    assert_eq!(events[0]["local_key"], signing["public_key"]);
}

#[test]
fn interrupted_cleanup_after_activation_preserves_evidence_without_locking_settings() {
    let l = Lab::new();
    unsigned_plaintext_successor(&l);
    let state = beta_state(&l);
    let spool = state.parent().unwrap().join("successor.pending");
    fs::create_dir(&spool).unwrap();
    fs::write(spool.join("unrelated"), b"keep").unwrap();
    l.success("beta", &["config", "set", "format", "json"]);
    l.success("beta", &["restore"]);
    assert_eq!(fs::read(spool.join("unrelated")).unwrap(), b"keep");
    assert_eq!(
        fs::read(l.dir("beta/notes/sub/file.md")).unwrap(),
        b"second\x00revision"
    );
}

#[test]
fn unsigned_migration_cannot_report_an_unverified_original_signature() {
    let l = Lab::new();
    unsigned_plaintext_successor(&l);
    let path = l.dir("older-state/0000000000000001.json");
    let mut entry: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    entry["original"]["mode"] = serde_json::json!("SIGNED_ENCRYPTED");
    fs::write(&path, serde_json::to_vec(&entry).unwrap()).unwrap();
    assert!(!l.run("beta", &["history", "--json"]).status.success());
    assert!(!l.run("beta", &["restore"]).status.success());
    assert!(!l.dir("beta/notes/sub/file.md").exists());
}

#[test]
fn public_recipients_can_be_retained_without_printing_private_material() {
    let l = Lab::new();
    init(&l, "alpha");
    let own = encrypted(&l, "alpha", &[]);
    start(&l, true);
    init(&l, "beta");
    let status = cmd(
        &l,
        "beta",
        &["encryption", "reuse", l.dir("alpha").to_str().unwrap()],
    );
    assert_eq!(status["recipient"], own);
    assert!(!status.to_string().contains("SECRET"));
    let entries = cmd(&l, "alpha", &["encryption", "recipients"]);
    assert_eq!(entries["recipients"][0]["recipient"], own);
    assert!(entries["recipients"][0]["id"].as_str().unwrap().len() == 64);
    init(&l, "new");
    let other = cmd(&l, "new", &["encryption", "keygen"])["recipient"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(l.dir("new-group.txt"), format!("{other}\n{own}\n")).unwrap();
    cmd(&l, "beta", &["encryption", "configure", "../new-group.txt"]);
    let done = migrate(&l, "alpha", "beta", "older-state");
    assert_eq!(done["retained"][0], entries["recipients"][0]["id"]);
    assert_eq!(done["added"].as_array().unwrap().len(), 1);
    assert_eq!(done["removed"].as_array().unwrap().len(), 0);
    l.success("beta", &["restore"]);
}

#[test]
fn reviewed_retry_reuses_ciphertexts_after_partial_publication() {
    retry_transition(false);
}

#[test]
fn interrupted_plaintext_export_requires_explicit_approval_again() {
    retry_transition(true);
}

fn retry_transition(to_plaintext: bool) {
    use sha2::{Digest, Sha256};
    let l = Lab::new();
    init(&l, "alpha");
    if to_plaintext {
        encrypted(&l, "alpha", &[]);
    }
    start(&l, true);
    init(&l, "beta");
    if !to_plaintext {
        encrypted(&l, "beta", &[]);
    }
    let state = beta_state(&l);
    let dir = state.parent().unwrap();
    let config = dir.join("config.json");
    let before = fs::read(&config).unwrap();
    let plan = transition(&l, "alpha", "beta", "older-state", &["--dry-run"]);
    assert_eq!(
        plan["path_counts"],
        serde_json::json!({"added":0,"lost":0,"retained":1,"deletions":0})
    );
    assert_eq!(plan["peers_must_rejoin"], true);
    let mut flags = vec!["--expect", plan["expect"].as_str().unwrap()];
    if to_plaintext {
        flags.push("--dangerous-plaintext");
    }
    let done = transition(&l, "alpha", "beta", "older-state", &flags);
    let after: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    let token = done["expect"].as_str().unwrap();
    let dst = l.dir("older-state");
    let copy = snapshot(&dst);
    let spool = dir.join("successor.pending");
    let objects = spool.join("objects");
    fs::create_dir_all(&objects).unwrap();
    let mut hashes = std::collections::BTreeMap::new();
    for (p, bytes) in &copy {
        let name = p.file_name().unwrap().to_str().unwrap();
        fs::write(objects.join(name), bytes).unwrap();
        hashes.insert(
            name,
            Sha256::digest(bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
        );
    }
    fs::write(&config, before).unwrap();
    fs::write(
        spool.join("prepared.json"),
        serde_json::to_vec(&serde_json::json!({
            "token":token,"signing":after["signing"],"head":done["head"],"objects":hashes
        }))
        .unwrap(),
    )
    .unwrap();
    fs::remove_file(dst.join("mergesync.json")).unwrap();
    fs::remove_file(dst.join("0000000000000002.json")).unwrap();
    let out = l.run("beta", &["config", "set", "format", "json"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("PROTECTION_TRANSITION_PENDING"));
    let src = l.dir("alpha");
    let mut args = vec![
        "encryption",
        "migrate",
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
        "--expect",
        token,
    ];
    if to_plaintext {
        let out = l.run("beta", &args);
        assert!(String::from_utf8_lossy(&out.stderr).contains("DANGEROUS_PLAINTEXT_REQUIRED"));
        assert!(!dst.join("mergesync.json").exists());
        args.push("--dangerous-plaintext");
    }
    fs::write(dst.join("unrelated"), b"preserve").unwrap();
    assert!(!l.run("beta", &args).status.success());
    assert_eq!(fs::read(dst.join("unrelated")).unwrap(), b"preserve");
    assert!(!dst.join("mergesync.json").exists());
    fs::remove_file(dst.join("unrelated")).unwrap();
    let key = state
        .join("signing")
        .join(after["signing"]["public_key"].as_str().unwrap())
        .join("publisher.key");
    let moved = l.dir("missing.key");
    fs::rename(&key, &moved).unwrap();
    let before = fs::read(&config).unwrap();
    let missing = l.run("beta", &args);
    assert!(!missing.status.success(), "{missing:?}");
    assert_eq!(fs::read(&config).unwrap(), before);
    assert!(spool.exists());
    assert!(!dst.join("mergesync.json").exists());
    fs::rename(moved, key).unwrap();
    let report = cmd(&l, "beta", &args);
    assert_eq!(report["activated"], true);
    assert!(!spool.exists());
    assert_eq!(snapshot(&dst), copy);
    l.success("beta", &["restore"]);
}

#[test]
fn converted_signed_history_keeps_unsigned_provenance() {
    let l = Lab::new();
    init(&l, "alpha");
    start(&l, false);
    let original = cmd(&l, "alpha", &["signing", "status"]);
    cmd(
        &l,
        "alpha",
        &["signing", "enable", original["head"].as_str().unwrap()],
    );
    fs::write(l.dir("alpha/notes/next.md"), b"signed").unwrap();
    l.success("alpha", &["sync"]);
    init(&l, "beta");
    encrypted(&l, "beta", &[]);
    let plan = transition(&l, "alpha", "beta", "older-state", &["--dry-run"]);
    assert_eq!(plan["unsigned_source_revisions"], 2);
    assert_eq!(
        plan["source_archive"],
        cmd(&l, "alpha", &["signing", "status"])["archive"]
    );
    assert_eq!(
        plan["destination_fingerprint"],
        cmd(&l, "beta", &["encryption", "status"])["fingerprint"]
    );
    transition(
        &l,
        "alpha",
        "beta",
        "older-state",
        &["--expect", plan["expect"].as_str().unwrap()],
    );
    let history = cmd(&l, "beta", &["history"]);
    assert_eq!(history[2]["revision"], 1);
    assert_eq!(history[2]["original_mode"], "UNSIGNED_PLAINTEXT");
    assert!(history[2]["original_signer"].is_null());
    assert_eq!(history[0]["original_mode"], "SIGNED_PLAINTEXT");
    assert!(history[0]["original_signer"].is_string());
    l.success("beta", &["restore", "--revision", "1"]);
    assert_eq!(
        fs::read(l.dir("beta/notes/sub/file.md")).unwrap(),
        b"client A"
    );
}

fn cmd(l: &Lab, p: &str, a: &[&str]) -> Value {
    let mut args = a.to_vec();
    args.push("--json");
    serde_json::from_str(&l.success(p, &args)).unwrap()
}

fn init(l: &Lab, p: &str) {
    fs::create_dir_all(l.dir(p).join("notes")).unwrap();
    fs::write(l.dir(p).join(".syncignore"), b"*.tmp\n").unwrap();
    l.success(p, &["init", "--id", "lab", "--root", "notes"]);
}

fn encrypted(l: &Lab, p: &str, additional: &[String]) -> String {
    let own = cmd(l, p, &["encryption", "keygen"])["recipient"]
        .as_str()
        .unwrap()
        .to_string();
    let mut all = additional.to_vec();
    all.push(own.clone());
    fs::write(l.dir("group.txt"), all.join("\n")).unwrap();
    cmd(l, p, &["encryption", "configure", "../group.txt"]);
    own
}

fn start(l: &Lab, signed: bool) {
    let target = l.dir("exchange");
    let mut args = vec![
        "remote",
        "add",
        "origin",
        target.to_str().unwrap(),
        "--init",
    ];
    if !signed {
        args.push("--unsigned");
    }
    l.success("alpha", &args);
    l.success("alpha", &["sync"]);
    fs::write(l.dir("alpha/notes/sub/file.md"), b"second\x00revision").unwrap();
    l.success("alpha", &["sync"]);
}

fn transition(l: &Lab, from: &str, to: &str, dir: &str, flags: &[&str]) -> Value {
    let source = l.dir(from);
    let dst = l.dir(dir);
    let mut args = vec![
        "encryption",
        "migrate",
        source.to_str().unwrap(),
        dst.to_str().unwrap(),
    ];
    args.extend(flags);
    cmd(l, to, &args)
}

fn migrate(l: &Lab, from: &str, to: &str, dir: &str) -> Value {
    let plan = transition(l, from, to, dir, &["--dry-run"]);
    assert_eq!(plan["revision"], 2);
    assert_eq!(plan["activated"], false);
    assert_eq!(fs::read_dir(l.dir(dir)).unwrap().count(), 0);
    transition(
        l,
        from,
        to,
        dir,
        &["--expect", plan["expect"].as_str().unwrap()],
    )
}

fn snapshot(path: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fs::read_dir(path)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            (p.clone(), fs::read(p).unwrap())
        })
        .collect()
}

#[test]
fn old_plaintext_and_signatures_survive_successor_and_recovery() {
    for signed in [true, false] {
        let l = Lab::new();
        init(&l, "alpha");
        start(&l, signed);
        let before = snapshot(&l.dir("exchange"));
        let original = cmd(&l, "alpha", &["signing", "status"]);
        init(&l, "beta");
        encrypted(&l, "beta", &[]);
        let done = migrate(&l, "alpha", "beta", "older-state");
        assert_eq!(done["activated"], true);
        assert_eq!(original["head"], done["source_head"]);
        assert_eq!(snapshot(&l.dir("exchange")), before);
        for bytes in snapshot(&l.dir("older-state")).values() {
            assert!(bytes.starts_with(b"age-encryption.org/v1\n"));
        }
        let history = cmd(&l, "beta", &["history"]);
        assert_eq!(history[0]["original_mode"], original["mode"]);
        assert_eq!(history[0]["original_signer"], original["public_key"]);
        assert_eq!(
            history[0]["mode"],
            if signed {
                "SIGNED_ENCRYPTED"
            } else {
                "UNSIGNED_ENCRYPTED"
            }
        );
        assert_eq!(
            history[0]["commit"],
            cmd(&l, "alpha", &["history"])[0]["commit"]
        );
        l.success("beta", &["restore", "--revision", "1"]);
        assert_eq!(
            fs::read(l.dir("beta/notes/sub/file.md")).unwrap(),
            b"client A"
        );
        l.success("beta", &["pull"]);
        assert_eq!(
            fs::read(l.dir("beta/notes/sub/file.md")).unwrap(),
            b"second\x00revision"
        );
        fs::write(l.dir("beta/notes/next.md"), b"third").unwrap();
        assert_eq!(cmd(&l, "beta", &["sync"])["revision"], 3);
        assert_eq!(snapshot(&l.dir("exchange")), before);
    }
}

#[test]
fn replace_a_lost_device_retain_recovery_and_confirm_plaintext_explicitly() {
    let l = Lab::new();
    init(&l, "alpha");
    init(&l, "recovery");
    let spare = cmd(&l, "recovery", &["encryption", "keygen"])["recipient"]
        .as_str()
        .unwrap()
        .to_owned();
    encrypted(&l, "alpha", std::slice::from_ref(&spare));
    start(&l, true);
    let before = snapshot(&l.dir("exchange"));
    init(&l, "beta");
    encrypted(&l, "beta", &[spare]);
    let done = migrate(&l, "alpha", "beta", "older-state");
    assert_eq!(done["removed"].as_array().unwrap().len(), 1);
    assert_eq!(done["added"].as_array().unwrap().len(), 1);
    assert_eq!(done["retained"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot(&l.dir("exchange")), before);
    l.success("beta", &["restore"]);
    init(&l, "plain");
    let dst = l.dir("published");
    fs::create_dir(&dst).unwrap();
    let plan = transition(&l, "beta", "plain", "published", &["--dry-run"]);
    assert_eq!(plan["plaintext_exposure"], true);
    let token = plan["expect"].as_str().unwrap();
    let out = l.run(
        "plain",
        &[
            "encryption",
            "migrate",
            l.dir("beta").to_str().unwrap(),
            dst.to_str().unwrap(),
            "--expect",
            token,
        ],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("DANGEROUS_PLAINTEXT_REQUIRED"));
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 0);
    transition(
        &l,
        "beta",
        "plain",
        "published",
        &["--dangerous-plaintext", "--expect", token],
    );
    l.success("plain", &["restore"]);
    assert_eq!(
        fs::read(l.dir("plain/notes/sub/file.md")).unwrap(),
        b"second\x00revision"
    );
    assert_eq!(
        cmd(&l, "plain", &["signing", "status"])["mode"],
        "SIGNED_PLAINTEXT"
    );
    assert_eq!(snapshot(&l.dir("exchange")), before);
}

#[test]
fn stale_preview_and_changed_selection_do_not_write_a_successor() {
    let l = Lab::new();
    init(&l, "alpha");
    start(&l, true);
    init(&l, "beta");
    encrypted(&l, "beta", &[]);
    let plan = transition(&l, "alpha", "beta", "older-state", &["--dry-run"]);
    fs::write(l.dir("alpha/notes/next.md"), b"later").unwrap();
    l.success("alpha", &["sync"]);
    let src = l.dir("alpha");
    let dst = l.dir("older-state");
    let cmd = [
        "encryption",
        "migrate",
        src.to_str().unwrap(),
        dst.to_str().unwrap(),
    ];
    let mut apply = cmd.to_vec();
    apply.extend(["--expect", plan["expect"].as_str().unwrap()]);
    assert!(!l.run("beta", &apply).status.success());
    fs::write(l.dir("beta/.syncignore"), b"*.other\n").unwrap();
    let mut preview = cmd.to_vec();
    preview.push("--dry-run");
    assert!(!l.run("beta", &preview).status.success());
    assert_eq!(fs::read_dir(&dst).unwrap().count(), 0);
}

#[test]
fn configured_checks_keep_the_migrated_plaintext_checkpoint() {
    let l = Lab::new();
    unsigned_plaintext_successor(&l);
    l.success("beta", &["restore"]);
    let doctor = l.run("beta", &["doctor", "--json"]);
    let checkpoint = cmd(&l, "beta", &["signing", "status"]);
    l.success(
        "beta",
        &["signing", "enable", checkpoint["head"].as_str().unwrap()],
    );
    let signed = cmd(&l, "beta", &["signing", "status"]);
    let access = l.run(
        "beta",
        &[
            "access",
            "set",
            signed["public_key"].as_str().unwrap(),
            "read-only",
            "--dry-run",
            "--json",
        ],
    );
    assert!(
        doctor.status.success() && access.status.success(),
        "{doctor:?} {access:?}"
    );
    let report: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert_eq!(report["status"]["remote"], "UP_TO_DATE");
    let preview: Value = serde_json::from_slice(&access.stdout).unwrap();
    assert_eq!(preview["revision"], 2);
    assert_eq!(preview["applied"], false);
}
