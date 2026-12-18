use super::{
    switch::{refused, snapshot, state},
    *,
};

pub(super) fn preview(lab: &Lab, op: &str, dst: &Path) -> Value {
    let before = snapshot(lab.0.path());
    let json = lab.success(
        "alpha",
        &[
            "remote",
            op,
            "origin",
            dst.to_str().unwrap(),
            "--dry-run",
            "--json",
        ],
    );
    assert!(snapshot(lab.0.path()) == before, "preview wrote files");
    serde_json::from_str(&json).unwrap()
}

#[test]
fn migrate_copies_only_committed_bytes_and_peer_follows() {
    let lab = pair();
    let dst = lab.dir("older-state");
    let path = dst.to_str().unwrap();
    fs::write(lab.dir("alpha/notes/sub/file.md"), b"second").unwrap();
    lab.success("alpha", &["sync"]);
    let archive = lab.dir("exchange");
    let committed = snapshot(&archive);
    for f in [
        ".upload-interrupted.tmp",
        "unused.bundle",
        "client.lock",
        "credentials.txt",
    ] {
        fs::write(archive.join(f), b"preserve").unwrap();
    }
    let source = snapshot(&archive);
    let journal = state(&lab).join("journal.json");
    let bytes = fs::read(&journal).unwrap();
    let plan = preview(&lab, "migrate", &dst);
    assert_eq!(plan["revision"], 2);
    let cmd = [
        "remote",
        "migrate",
        "origin",
        path,
        "--expect",
        plan["expect"].as_str().unwrap(),
    ];
    lab.success("alpha", &cmd);
    lab.success("alpha", &cmd);
    assert_eq!(fs::read(journal).unwrap(), bytes);
    assert!(lab.success("alpha", &["remote", "list"]).contains(path));
    assert_eq!(snapshot(&dst).len(), committed.len());
    for (p, b) in committed {
        assert_eq!(fs::read(dst.join(p.file_name().unwrap())).unwrap(), b);
    }
    let peer: Value = serde_json::from_str(&lab.success(
        "beta",
        &["remote", "switch", "origin", path, "--dry-run", "--json"],
    ))
    .unwrap();
    lab.success(
        "beta",
        &[
            "remote",
            "switch",
            "origin",
            path,
            "--expect",
            peer["expect"].as_str().unwrap(),
        ],
    );
    lab.success("beta", &["pull"]);
    assert_eq!(
        fs::read(lab.dir("beta/notes/sub/file.md")).unwrap(),
        b"second"
    );
    assert_eq!(snapshot(&archive), source);
}

#[test]
fn migration_checks_source_and_destination_before_writing() {
    let lab = pair();
    let dst = lab.dir("older-state");
    let path = dst.to_str().unwrap();
    let plan = preview(&lab, "migrate", &dst);
    let cmd = [
        "remote",
        "migrate",
        "origin",
        path,
        "--expect",
        plan["expect"].as_str().unwrap(),
    ];
    fs::write(dst.join("unknown"), "keep").unwrap();
    refused(&lab, &cmd, "TARGET_NOT_EMPTY");
    fs::remove_file(dst.join("unknown")).unwrap();
    fs::write(lab.dir("alpha/notes/edit"), "new").unwrap();
    refused(&lab, &cmd, "LOCAL_CHANGES");
    lab.success("alpha", &["sync"]);
    refused(&lab, &cmd, "TARGET_CHANGED");
    let item: Value =
        serde_json::from_slice(&fs::read(lab.dir("exchange/0000000000000001.json")).unwrap())
            .unwrap();
    fs::write(
        lab.dir("exchange").join(format!(
            "{}.bundle",
            item["bundle_sha256"].as_str().unwrap()
        )),
        b"bad",
    )
    .unwrap();
    refused(
        &lab,
        &["remote", "migrate", "origin", path, "--dry-run"],
        "INVALID_HISTORY",
    );
}

#[test]
fn migrate_resumes_only_matching_partial_copy_and_preserves_reset_records() {
    let lab = pair();
    let retained = snapshot(&lab.dir("exchange"));
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    lab.success("alpha", &["sync"]);
    // Reconstruct a retained complete pre-reset chain, then corrupt it.
    for (p, bytes) in &retained {
        fs::write(p, bytes).unwrap();
    }
    let dst = lab.dir("older-state");
    let path = dst.to_str().unwrap();
    let (bundle, original) = retained
        .iter()
        .find(|(p, _)| p.extension().unwrap() == "bundle")
        .unwrap();
    fs::write(bundle, b"corrupt").unwrap();
    refused(
        &lab,
        &["remote", "migrate", "origin", path, "--dry-run"],
        "INVALID_HISTORY",
    );
    fs::write(bundle, original).unwrap();
    let plan = preview(&lab, "migrate", &dst);
    let token = plan["expect"].as_str().unwrap();
    let cmd = ["remote", "migrate", "origin", path, "--expect", token];
    let state = state(&lab);
    let config = state.parent().unwrap().join("config.json");
    let before = fs::read(&config).unwrap();
    lab.success("alpha", &cmd);
    let copied = snapshot(&dst);
    for (p, bytes) in retained {
        assert_eq!(fs::read(dst.join(p.file_name().unwrap())).unwrap(), bytes);
    }
    assert!(dst.join("0000000000000002.json").exists());
    fs::write(&config, before).unwrap();
    fs::write(state.join("migrate.pending"), token).unwrap();
    fs::remove_file(dst.join("mergesync.json")).unwrap();
    fs::remove_file(dst.join("0000000000000003.json")).unwrap();
    refused(&lab, &["sync"], "MIGRATION_PENDING");
    fs::write(dst.join("extra"), b"unknown").unwrap();
    refused(&lab, &cmd, "TARGET_CHANGED");
    fs::remove_file(dst.join("extra")).unwrap();
    fs::write(dst.join(".upload-interrupted.tmp"), b"orphan").unwrap();
    lab.success("alpha", &cmd);
    assert_eq!(
        fs::read(dst.join(".upload-interrupted.tmp")).unwrap(),
        b"orphan"
    );
    fs::remove_file(dst.join(".upload-interrupted.tmp")).unwrap();
    assert_eq!(snapshot(&dst), copied);
    assert!(!state.join("migrate.pending").exists());
}
