use super::*;

fn team() -> (Lab, String) {
    let lab = setup();
    fs::write(lab.dir("alpha/notes/index.md"), "index").unwrap();
    for dir in ["global", "family", "policy", "projects"] {
        fs::create_dir(lab.dir(&format!("alpha/notes/{dir}"))).unwrap();
        fs::write(lab.dir(&format!("alpha/notes/{dir}/start.md")), dir).unwrap();
    }
    lab.success("alpha", &["sync"]);
    add_peer(&lab, &info(&lab, "alpha"));
    let key = info(&lab, "beta")["public_key"]
        .as_str()
        .unwrap()
        .to_string();
    (lab, key)
}

fn grant(l: &Lab, who: &str, key: &str, dirs: &[&str]) {
    let mut args = vec!["access", "set", key];
    if dirs.is_empty() {
        args.push("read-only");
    } else {
        args.push("write");
        args.extend_from_slice(dirs);
    }
    args.push("--dry-run");
    let preview = cmd(l, who, &args);
    assert_eq!(preview["read"], "entire_archive");
    assert_eq!(preview["write"], serde_json::json!(dirs));
    args.pop();
    args.extend(["--expect", preview["expect"].as_str().unwrap()]);
    let applied = cmd(l, who, &args);
    assert_eq!(applied["applied"], true);
}
const ALLOWED: &[&str] = &["notes/global", "notes/projects", "file:notes/index.md"];

fn assert_scratch_removed(lab: &Lab, who: &str) {
    let config = cmd(lab, who, &["config", "list"]);
    let state = config["state"].as_str().unwrap();
    for entry in fs::read_dir(state).unwrap() {
        let dir = entry.unwrap();
        assert!(
            !dir.file_name().to_string_lossy().starts_with(".tmp"),
            "leftover in {who} {:?}",
            dir.path()
        );
    }
}

#[test]
fn local_audit_distinguishes_policy_from_signed_revisions() {
    let (lab, key) = team();
    let before = cmd(&lab, "alpha", &["audit"]);
    assert_eq!(before["verification"], "local_unsigned");
    let initial = info(&lab, "alpha");
    cmd(
        &lab,
        "alpha",
        &["access", "set", &key, "read-only", "--dry-run"],
    );
    assert_eq!(before, cmd(&lab, "alpha", &["audit"]));
    grant(&lab, "alpha", &key, ALLOWED);
    grant(&lab, "alpha", &key, &[]);
    let log = cmd(&lab, "alpha", &["audit"]);
    let entries = log["events"].as_array().unwrap();
    let last = entries.last().unwrap();
    assert_eq!(last["operation"], "access.set");
    assert_eq!(last["local_key"], initial["public_key"]);
    assert_eq!(
        last["before"]["write_limits"][&key],
        serde_json::json!(ALLOWED)
    );
    assert_eq!(last["after"]["write_limits"][&key], serde_json::json!([]));
    assert_eq!(last["after"]["head"], initial["head"]);
    assert!(last["at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(info(&lab, "alpha")["head"], initial["head"]);
}

#[test]
fn two_writable_two_read_only_and_owner_updates() {
    let (lab, key) = team();
    grant(&lab, "alpha", &key, ALLOWED);
    grant(&lab, "beta", &key, ALLOWED);
    assert!(
        !lab.run("alpha", &["signing", "trust", &key])
            .status
            .success()
    );
    assert!(!lab.run("alpha", &["invite", "create"]).status.success());
    fs::write(lab.dir("beta/notes/index.md"), "shared index").unwrap();
    for dir in ["projects", "global"] {
        fs::write(lab.dir(&format!("beta/notes/{dir}/new.md")), "from peer").unwrap();
    }
    lab.success("beta", &["sync"]);
    lab.success("alpha", &["pull"]);
    for who in ["alpha", "beta"] {
        assert_scratch_removed(&lab, who);
    }
    assert_eq!(
        fs::read(lab.dir("alpha/notes/index.md")).unwrap(),
        b"shared index"
    );
    for dir in ["projects", "global"] {
        assert_eq!(
            fs::read(lab.dir(&format!("alpha/notes/{dir}/new.md"))).unwrap(),
            b"from peer"
        );
    }
    fs::write(lab.dir("alpha/notes/policy/start.md"), "owner").unwrap();
    lab.success("alpha", &["sync"]);
    lab.success("beta", &["pull"]);
    assert_eq!(
        fs::read(lab.dir("beta/notes/policy/start.md")).unwrap(),
        b"owner"
    );
    let r = info(&lab, "alpha");
    let file = lab.dir("beta/notes/family/start.md");
    fs::remove_file(&file).unwrap();
    fs::write(lab.dir("beta/notes/projects/allowed.md"), "ok").unwrap();
    for action in ["sync", "push"] {
        let out = lab.run("beta", &[action]);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("WRITE_DENIED"),
            "{out:?}"
        );
    }
    #[cfg(feature = "mcp")]
    {
        let messages = mcp::rpc(
            &lab,
            "beta",
            true,
            &[("mergesync_sync", serde_json::json!({}))],
        );
        assert!(messages[2].to_string().contains("WRITE_DENIED"));
    }
    assert_eq!(cmd(&lab, "beta", &["status"])["pending"], 0);
    assert_eq!(info(&lab, "alpha"), r);
    assert!(!file.exists());
    fs::write(file, "family").unwrap();
    let adjacent = lab.dir("beta/notes/index.md.bak");
    fs::write(&adjacent, "not allowed").unwrap();
    assert!(!lab.run("beta", &["sync"]).status.success());
    fs::remove_file(adjacent).unwrap();
    fs::create_dir(lab.dir("beta/notes/projects-other")).unwrap();
    fs::write(lab.dir("beta/notes/projects-other/new.md"), "x").unwrap();
    assert!(!lab.run("beta", &["sync"]).status.success());
}

#[test]
fn restricted_resolution_preserves_read_only_files_from_the_reviewed_tip() {
    let (lab, key) = team();
    for who in ["alpha", "beta"] {
        grant(&lab, who, &key, &["file:notes/index.md"]);
    }
    fs::write(lab.dir("alpha/notes/index.md"), "remote").unwrap();
    fs::write(lab.dir("alpha/notes/policy/start.md"), "owner").unwrap();
    lab.success("alpha", &["sync"]);
    fs::write(lab.dir("beta/notes/index.md"), "local").unwrap();
    let conflict = lab.run("beta", &["sync"]);
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("CONFLICT"));
    let status = cmd(&lab, "beta", &["status"]);
    let resolve = [
        "resolve",
        "--reviewed",
        status["conflict"].as_str().unwrap(),
    ];
    let config = cmd(&lab, "beta", &["config", "list"]);
    let journal = Path::new(config["state"].as_str().unwrap()).join("journal.json");
    let original = fs::read(&journal).unwrap();
    fs::write(lab.dir("beta/notes/index.md"), "reviewed").unwrap();
    let denied = lab.run("beta", &resolve);
    assert!(String::from_utf8_lossy(&denied.stderr).contains("WRITE_DENIED"));
    assert!(
        fs::read(&journal).unwrap() == original,
        "replaced pending work"
    );
    fs::write(lab.dir("beta/notes/policy/start.md"), "owner").unwrap();
    fs::write(lab.dir("alpha/notes/policy/start.md"), "new policy").unwrap();
    lab.success("alpha", &["sync"]);
    let stale = lab.run("beta", &resolve);
    assert!(String::from_utf8_lossy(&stale.stderr).contains("CONFLICT"));
    let before: Value = serde_json::from_slice(&original).unwrap();
    let after: Value = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
    assert_eq!(after["pending"], before["pending"]);
    assert_ne!(after["conflict"], before["conflict"]);
    fs::write(lab.dir("beta/notes/policy/start.md"), "new policy").unwrap();
    lab.success(
        "beta",
        &["resolve", "--reviewed", after["conflict"].as_str().unwrap()],
    );
    lab.success("alpha", &["pull"]);
    assert_eq!(
        fs::read(lab.dir("alpha/notes/index.md")).unwrap(),
        b"reviewed"
    );
    assert_eq!(
        fs::read(lab.dir("alpha/notes/policy/start.md")).unwrap(),
        b"new policy"
    );
    assert_eq!(cmd(&lab, "beta", &["status"])["pending"], 0);
}

#[test]
fn owner_rejects_even_transient_forbidden_changes_from_unrestricted_client() {
    let (l, key) = team();
    grant(&l, "alpha", &key, ALLOWED);
    let file = l.dir("beta/notes/family/start.md");
    fs::write(&file, "outside grant").unwrap();
    l.success("beta", &["sync"]);
    fs::write(&file, "family").unwrap();
    l.success("beta", &["sync"]);
    for args in [
        &["pull"][..],
        &["status"],
        &["sync"],
        &["history"],
        &["signing", "status"],
        &["history", "--revision", "3"],
    ] {
        let out = l.run("alpha", args);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("WRITE_DENIED"),
            "{out:?}"
        );
    }
    assert_scratch_removed(&l, "alpha");
    assert_eq!(
        fs::read(l.dir("alpha/notes/family/start.md")).unwrap(),
        b"family"
    );
}

#[test]
fn revoking_after_an_allowed_edit_retains_verified_history() {
    let (l, key) = team();
    grant(&l, "alpha", &key, ALLOWED);
    fs::write(l.dir("beta/notes/projects/start.md"), "permitted").unwrap();
    l.success("beta", &["sync"]);
    l.success("alpha", &["pull"]);
    grant(&l, "alpha", &key, &[]);
    let accepted = info(&l, "alpha");
    assert_eq!(accepted["revision"], 3);
    assert_eq!(accepted["write_limits"][&key], serde_json::json!([]));
    fs::write(l.dir("beta/notes/projects/start.md"), "stale writer").unwrap();
    l.success("beta", &["sync"]);
    let out = l.run("alpha", &["pull"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("WRITE_DENIED"));
    assert_eq!(
        fs::read(l.dir("alpha/notes/projects/start.md")).unwrap(),
        b"permitted"
    );
}

#[test]
fn stale_preview_and_invalid_scopes_fail_closed() {
    let (l, key) = team();
    for dir in [
        "notes/../src",
        "notes/Global",
        "notes/missing",
        "src",
        "notes/projects/start.md",
        "notes/global/",
        "notes/.git",
    ] {
        assert!(
            !l.run("alpha", &["access", "set", &key, "write", dir, "--dry-run"])
                .status
                .success(),
            "{dir}"
        );
    }
    let old = cmd(
        &l,
        "alpha",
        &["access", "set", &key, "write", "notes/global", "--dry-run"],
    );
    fs::write(l.dir("alpha/notes/global/n.md"), "owner").unwrap();
    l.success("alpha", &["sync"]);
    assert!(
        !l.run(
            "alpha",
            &[
                "access",
                "set",
                &key,
                "write",
                "notes/global",
                "--expect",
                old["expect"].as_str().unwrap()
            ]
        )
        .status
        .success()
    );
    assert!(
        !info(&l, "alpha")["trusted"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(key))
    );
    l.success("beta", &["pull"]);
    grant(&l, "beta", &key, &[]);
    fs::write(l.dir("beta/notes/projects/start.md"), "read only").unwrap();
    assert!(!l.run("beta", &["sync"]).status.success());
    assert_eq!(cmd(&l, "beta", &["status"])["pending"], 0);
}
