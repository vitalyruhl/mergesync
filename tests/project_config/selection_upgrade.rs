use super::*;

#[test]
fn fresh_clients_recover_complete_nested_fixture_from_either_revision() {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;

    fn inventory(root: &Path, dir: &Path, hashes: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let item = entry.unwrap();
            let path = item.path();
            if item.file_type().unwrap().is_dir() {
                inventory(root, &path, hashes);
            } else {
                assert!(item.file_type().unwrap().is_file());
                let name = path.strip_prefix(root).unwrap().to_owned();
                let hash = Sha256::digest(fs::read(path).unwrap()).to_vec();
                assert!(hashes.insert(name, hash).is_none());
            }
        }
    }

    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["config", "upgrade", "include"]);
    let root = lab.dir("alpha/notes/compat/0.0.5");
    let mut files = [
        ("a/.syncignore", "*.tmp\n"),
        ("a/notes/hidden/new.md", "nested\n"),
        ("a/notes/one.md", "Grüße\r\n"),
        ("exchange/0000000000000001.json", "1"),
        ("exchange/0000000000000002.json", "2"),
        ("exchange/first.bundle", "first"),
        ("exchange/second.bundle", "second"),
        ("exchange/mergesync.json", "{}"),
    ];
    let mut revisions = Vec::new();
    for rev in ["1", "2"] {
        if rev == "2" {
            files[0].1 = "*.md\r\n";
            files[2].1 = "更新\n";
        }
        let mut expected = BTreeMap::new();
        for (name, data) in files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
            expected.insert(PathBuf::from(name), Sha256::digest(data).to_vec());
        }
        lab.success("alpha", &["push"]);
        revisions.push((rev, expected));
    }
    fs::rename(lab.dir("alpha"), lab.dir("offline")).unwrap();
    for (rev, expected) in revisions {
        let client = format!("reader-{rev}");
        bind(&lab, &client);
        lab.success(&client, &["config", "upgrade", "include"]);
        lab.success(&client, &["restore", "--revision", rev]);
        let dir = lab.dir(&client).join("notes/compat/0.0.5");
        let mut actual = BTreeMap::new();
        inventory(&dir, &dir, &mut actual);
        assert_eq!(actual, expected);
    }
}

#[test]
fn unsafe_nested_data_stops_upgrade_without_saving_changes() {
    let lab = Lab::new();
    lab.init();
    let old = lab.success("alpha", &["config", "list", "--json"]);
    let nested = lab.dir("alpha/notes/sub/.syncignore");
    fs::write(&nested, "-----BEGIN PRIVATE KEY-----").unwrap();
    let denied = lab.run("alpha", &["config", "upgrade", "include"]);
    assert!(String::from_utf8_lossy(&denied.stderr).contains("SENSITIVE_FILE"));
    assert_eq!(lab.success("alpha", &["config", "list", "--json"]), old);
    fs::remove_file(&nested).unwrap();
    fs::hard_link(lab.dir("alpha/notes/sub/file.md"), &nested).unwrap();
    assert!(
        !lab.run("alpha", &["config", "upgrade", "include"])
            .status
            .success()
    );
    fs::remove_file(&nested).unwrap();
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("child.md"), "excluded").unwrap();
    fs::write(lab.dir("alpha/notes/.SYNCIGNORE"), "case variant").unwrap();
    lab.success("alpha", &["config", "upgrade", "include"]);
    let diff: Value = serde_json::from_str(&lab.success("alpha", &["diff", "--json"])).unwrap();
    assert_eq!(diff["added"], serde_json::json!(["notes/sub/file.md"]));
}

#[test]
fn interrupted_cutovers_block_profile_upgrades() {
    let lab = Lab::new();
    lab.init();
    let old = lab.success("alpha", &["config", "list", "--json"]);
    let config: Value = serde_json::from_str(&old).unwrap();
    let state = Path::new(config["state"].as_str().unwrap());
    for (name, reason) in [
        ("switch.pending", "SWITCH_PENDING"),
        ("reseed.pending", "RESEED_PENDING"),
        ("migrate.pending", "MIGRATION_PENDING"),
    ] {
        let marker = state.join(name);
        fs::write(&marker, b"interrupted").unwrap();
        let denied = lab.run("alpha", &["config", "upgrade", "include"]);
        assert!(
            String::from_utf8_lossy(&denied.stderr).contains(reason),
            "{denied:?}"
        );
        assert_eq!(fs::read(&marker).unwrap(), b"interrupted");
        fs::remove_file(marker).unwrap();
        assert_eq!(lab.success("alpha", &["config", "list", "--json"]), old);
    }
    lab.success("alpha", &["config", "upgrade", "include"]);
}

#[test]
fn joining_existing_legacy_archive_rejects_an_incompatible_choice() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["push"]);
    bind(&lab, "beta");
    let old = lab.success("beta", &["config", "list", "--json"]);
    let denied = lab.run("beta", &["config", "upgrade", "include"]);
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains("SCOPE_CHANGED"),
        "{denied:?}"
    );
    assert_eq!(lab.success("beta", &["config", "list", "--json"]), old);
    lab.success("beta", &["restore"]);
}

#[test]
fn an_unattended_upgrade_only_previews_and_never_prompts() {
    let lab = Lab::new();
    lab.init();
    let old = lab.success("alpha", &["config", "list", "--json"]);
    let report: Value =
        serde_json::from_str(&lab.success("alpha", &["config", "upgrade", "--json"])).unwrap();
    assert_eq!(report["decision_required"], true);
    assert_eq!(lab.success("alpha", &["config", "list", "--json"]), old);
    assert!(
        !lab.run("alpha", &["config", "upgrade", "include", "--dry-run"])
            .status
            .success()
    );
}

fn bind(lab: &Lab, dir: &str) {
    fs::create_dir_all(lab.dir(dir).join("notes")).unwrap();
    fs::write(lab.dir(dir).join(".syncignore"), "*.tmp\n").unwrap();
    lab.success(
        dir,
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
}

#[test]
fn nested_data_round_trips_without_activating_rules() {
    let lab = Lab::new();
    lab.init();
    let nested = lab.dir("alpha/notes/sub/.syncignore");
    fs::write(&nested, "*.md\r\n").unwrap();
    fs::write(lab.dir("alpha/notes/sub/omit.tmp"), "private").unwrap();
    let preview = lab.success("alpha", &["config", "upgrade", "--dry-run", "--json"]);
    assert!(preview.contains("notes/sub/.syncignore"));
    assert!(
        !lab.run("alpha/notes/sub", &["config", "list"])
            .status
            .success()
    );
    lab.success("alpha", &["config", "upgrade", "include"]);
    lab.success("alpha/notes/sub", &["push"]);
    fs::write(&nested, "!*.tmp\n").unwrap();
    fs::write(lab.dir("alpha/notes/sub/file.md"), "weiß\n").unwrap();
    lab.success("alpha", &["push"]);
    fs::rename(lab.dir("alpha"), lab.dir("offline")).unwrap();
    for (name, rev, policy, sibling) in [
        ("beta", "1", "*.md\r\n", "client A"),
        ("fresh", "2", "!*.tmp\n", "weiß\n"),
    ] {
        bind(&lab, name);
        lab.success(name, &["config", "upgrade", "include"]);
        lab.success(name, &["restore", "--revision", rev]);
        let dir = lab.dir(name).join("notes/sub");
        assert_eq!(
            fs::read(dir.join(".syncignore")).unwrap(),
            policy.as_bytes()
        );
        assert_eq!(fs::read(dir.join("file.md")).unwrap(), sibling.as_bytes());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    }
    bind(&lab, "legacy");
    let out = lab.run("legacy", &["restore"]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("SCOPE_CHANGED"),
        "{out:?}"
    );
    assert_eq!(fs::read_dir(lab.dir("legacy/notes")).unwrap().count(), 0);
}

#[test]
fn existing_history_refuses_silent_scope_change() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["push"]);
    let old = lab.success("alpha", &["config", "list", "--json"]);
    let denied = lab.run("alpha", &["config", "upgrade", "include"]);
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains("SCOPE_CHANGED"),
        "{denied:?}"
    );
    assert_eq!(lab.success("alpha", &["config", "list", "--json"]), old);
    lab.success("alpha", &["config", "upgrade", "legacy"]);
    lab.success("alpha", &["config", "upgrade", "legacy"]);
    assert!(lab.success("alpha", &["status"]).contains("UP_TO_DATE"));
}

#[test]
fn eligible_marker_is_data_but_exclusions_and_child_bindings_win() {
    let lab = Lab::new();
    lab.init();
    fs::write(lab.dir("alpha/notes/sub/.syncignore"), "*.md\n").unwrap();
    fs::write(lab.dir("alpha/src/.syncignore"), "*.md\n").unwrap();
    lab.success("alpha", &["config", "upgrade", "include"]);
    assert!(!lab.run("alpha/src", &["config", "list"]).status.success());
    lab.success("alpha/notes/sub", &["config", "list"]);
    fs::write(lab.dir("alpha/.syncignore"), "notes/sub/.syncignore\n").unwrap();
    assert!(
        !lab.run("alpha/notes/sub", &["config", "list"])
            .status
            .success()
    );
    fs::write(lab.dir("alpha/.syncignore"), "*.tmp\n").unwrap();
    fs::write(
        lab.dir("alpha/extra.json"),
        r#"{"excluded":{"names":[".syncignore"]}}"#,
    )
    .unwrap();
    lab.success("alpha", &["config", "set", "rules", "extra.json"]);
    assert!(
        !lab.run("alpha/notes/sub", &["config", "list"])
            .status
            .success()
    );
    lab.success(
        "alpha/notes/sub",
        &["init", "--id", "child", "--project", "."],
    );
    assert!(
        lab.success("alpha/notes/sub", &["config", "list", "--json"])
            .contains("child")
    );
}
