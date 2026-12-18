use super::{
    switch::{refused, snapshot},
    *,
};

fn standalone() -> Lab {
    let lab = Lab::new();
    lab.success("alpha", &["init", "--id", "lab", "--root", "notes"]);
    lab
}

#[test]
fn one_time_save_is_offline_filtered_and_independent() {
    let lab = standalone();
    fs::write(lab.dir("alpha/notes/ignore.tmp"), b"ignored").unwrap();
    let dst = lab.dir("backup");
    let path = dst.to_str().unwrap();
    let before = snapshot(lab.0.path());
    let preview: Value = serde_json::from_str(
        &lab.success("alpha", &["save", "notes", path, "--dry-run", "--json"]),
    )
    .unwrap();
    assert_eq!(preview["files"], 1);
    assert_eq!(preview["path"], path);
    assert!(!dst.exists());
    assert_eq!(snapshot(lab.0.path()), before);
    lab.success("alpha", &["save", "notes", path]);
    assert_eq!(fs::read(dst.join("sub/file.md")).unwrap(), b"client A");
    assert!(!dst.join("ignore.tmp").exists());
    refused(&lab, &["save", "notes", path, "--once"], "TARGET_NOT_EMPTY");
    fs::remove_dir_all(&dst).unwrap();
    assert_eq!(snapshot(lab.0.path()), before);
    lab.success("alpha", &["save", "notes", "saves/a", "--once"]);
    assert_eq!(
        fs::read(lab.dir("alpha/saves/a/sub/file.md")).unwrap(),
        b"client A"
    );
    assert!(!lab.run("alpha", &["add", "saves"]).status.success());
}

#[test]
fn saves_in_a_different_checkout_warn_and_cannot_be_selected() {
    let lab = standalone();
    let dest = lab.dir("beta/saved");
    let report: Value = serde_json::from_str(&lab.success(
        "alpha",
        &["save", "notes", dest.to_str().unwrap(), "--json"],
    ))
    .unwrap();
    assert!(report["warning"].as_str().unwrap().contains("Git"));
    lab.success("beta", &["init", "--id", "other", "--root", "notes"]);
    assert!(!lab.run("beta", &["add", "saved"]).status.success());
}

#[test]
fn save_never_writes_to_a_selected_root_state_or_remote() {
    let lab = pair();
    let state = switch::state(&lab);
    for dst in [
        lab.dir("alpha/notes/sub/out"),
        lab.dir("exchange/out"),
        state.join("out"),
    ] {
        refused(
            &lab,
            &["save", "notes", dst.to_str().unwrap()],
            "UNSAFE_PATH",
        );
        assert!(!dst.exists());
    }
    refused(&lab, &["save", "src", "backup"], "UNAPPROVED_ROOT");
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    let before = snapshot(&state);
    lab.success("alpha", &["save", "notes", "backup"]);
    assert_eq!(snapshot(&state), before);
    assert!(!lab.dir("exchange").exists());
    assert_eq!(
        fs::read(lab.dir("alpha/backup/sub/file.md")).unwrap(),
        b"client A"
    );
}

fn register(lab: &Lab, dest: &str) -> String {
    let response: Value =
        serde_json::from_str(&lab.success("alpha", &["save", "notes", dest, "--always", "--json"]))
            .unwrap();
    response["id"].as_str().unwrap().to_owned()
}

#[test]
fn recurring_rules_preview_run_and_remove_without_overwrite() {
    let lab = standalone();
    let dest = lab.dir("archive/{year}/notes-{date}-{datetime}");
    let dest = dest.to_str().unwrap();
    let before = snapshot(lab.0.path());
    lab.success("alpha", &["save", "notes", dest, "--always", "--dry-run"]);
    assert_eq!(snapshot(lab.0.path()), before);
    let id = register(&lab, dest);
    assert!(!lab.dir("archive").exists());
    assert!(lab.success("alpha", &["save", "list"]).contains(&id));
    let before = snapshot(lab.0.path());
    let preview: Value =
        serde_json::from_str(&lab.success("alpha", &["save", "test", &id, "--json"])).unwrap();
    let relative = Path::new(preview["path"].as_str().unwrap())
        .strip_prefix(lab.dir("archive"))
        .unwrap();
    assert!(!relative.to_str().unwrap().contains('{'));
    assert_eq!(relative.components().count(), 2);
    assert_eq!(snapshot(lab.0.path()), before);
    let saved: Value =
        serde_json::from_str(&lab.success("alpha", &["save", "run", &id, "--json"])).unwrap();
    let path = Path::new(saved["path"].as_str().unwrap());
    assert_eq!(fs::read(path.join("sub/file.md")).unwrap(), b"client A");
    lab.success("alpha", &["save", "remove", &id]);
    assert!(!lab.success("alpha", &["save", "list"]).contains(&id));
    assert!(path.exists());
    refused(&lab, &["save", "run", &id], "UNKNOWN_SAVE");
}

#[test]
fn fixed_and_repeated_destinations_keep_previous_copies() {
    let lab = standalone();
    let id = register(&lab, "saves/fixed");
    let run = || -> Value {
        serde_json::from_str(&lab.success("alpha", &["save", "run", &id, "--json"])).unwrap()
    };
    let first = run();
    fs::write(lab.dir("alpha/notes/sub/file.md"), b"second").unwrap();
    let second = run();
    assert_ne!(first["path"], second["path"]);
    for saved in [&first, &second] {
        assert_eq!(
            Path::new(saved["path"].as_str().unwrap()).parent(),
            Some(lab.dir("alpha/saves/fixed").as_path())
        );
    }
    assert_eq!(
        fs::read(Path::new(first["path"].as_str().unwrap()).join("sub/file.md")).unwrap(),
        b"client A"
    );
    lab.success("alpha", &["save", "remove", &id]);
    assert!(!lab.run("alpha", &["add", "saves"]).status.success());
}

#[test]
fn automatic_save_after_sync_is_retryable_and_does_not_change_revision() {
    let lab = pair();
    let dest = lab.dir("disk/backup");
    fs::create_dir(lab.dir("disk")).unwrap();
    let id = register(&lab, dest.to_str().unwrap());
    let sync =
        || -> Value { serde_json::from_str(&lab.success("alpha", &["sync", "--json"])).unwrap() };
    let first = sync();
    let saved_file = || {
        fs::read_dir(&dest)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
            .join("sub/file.md")
    };
    let original = saved_file();
    assert_eq!(first["revision"], 1);
    assert_eq!(first["saves"][0]["status"], "SAVED");
    assert_eq!(fs::read(&original).unwrap(), b"client A");
    assert_eq!(sync()["saves"][0]["status"], "UNCHANGED");
    fs::rename(lab.dir("disk"), lab.dir("offline")).unwrap();
    fs::write(lab.dir("alpha/notes/sub/file.md"), b"new").unwrap();
    let missed = sync();
    assert_eq!(missed["remote"], "VERIFIED");
    assert_eq!(missed["revision"], 2);
    assert_eq!(missed["saves"][0]["status"], "FAILED");
    assert_eq!(missed["saves"][0]["id"], id);
    #[cfg(feature = "mcp")]
    {
        let reply = mcp::rpc(
            &lab,
            "alpha",
            false,
            &[("mergesync_saves", serde_json::json!({}))],
        );
        let summary = &reply[2]["result"]["structuredContent"]["rules"][0];
        assert_eq!(summary["status"], "SAVED");
        assert_eq!(summary["last_automatic"]["status"], "FAILED");
        assert_eq!(
            summary["last_automatic"]["error"],
            missed["saves"][0]["error"]
        );
        assert!(!summary.to_string().contains("disk"));
    }
    assert!(!lab.dir("disk").exists());
    fs::rename(lab.dir("offline"), lab.dir("disk")).unwrap();
    let retry = sync();
    assert_eq!(retry["revision"], 2);
    assert_eq!(retry["saves"][0]["status"], "SAVED");
    assert_eq!(sync()["saves"][0]["status"], "UNCHANGED");
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
    fs::remove_file(lab.dir("alpha/notes/sub/file.md")).unwrap();
    assert_eq!(sync()["saves"][0]["status"], "SAVED");
    assert_eq!(fs::read(&original).unwrap(), b"client A");
}

#[test]
fn retry_verifies_a_copy_when_its_acknowledgement_was_lost() {
    let lab = pair();
    let dest = lab.dir("backup");
    register(&lab, dest.to_str().unwrap());
    lab.success("alpha", &["sync"]);
    let receipt = fs::read_dir(switch::state(&lab))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("save-")
        })
        .unwrap();
    let mut saved: Value = serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    saved["complete"] = false.into();
    let interrupt = || fs::write(&receipt, serde_json::to_vec(&saved).unwrap()).unwrap();
    interrupt();
    lab.success("alpha", &["sync"]);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&receipt).unwrap()).unwrap()["complete"],
        true
    );
    interrupt();
    let file = Path::new(saved["path"].as_str().unwrap()).join("sub/file.md");
    fs::write(&file, b"unrelated edit").unwrap();
    lab.success("alpha", &["sync"]);
    assert_eq!(fs::read_dir(dest).unwrap().count(), 2);
    assert_eq!(fs::read(file).unwrap(), b"unrelated edit");
    assert_eq!(
        fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(),
        b"client A"
    );
}

#[test]
fn failed_sync_never_triggers_a_save() {
    let lab = pair();
    let dest = lab.dir("backup");
    register(&lab, dest.to_str().unwrap());
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    fs::write(lab.dir("alpha/notes/sub/file.md"), b"new").unwrap();
    assert!(!lab.run("alpha", &["sync"]).status.success());
    assert!(!dest.exists());
}
#[cfg(feature = "mcp")]
#[test]
fn sync_via_mcp_obeys_registered_rules_without_accepting_overrides() {
    let lab = pair();
    let dest = lab.dir("private-backup");
    register(&lab, dest.to_str().unwrap());
    let replies = super::mcp::rpc(
        &lab,
        "alpha",
        true,
        &[
            ("mergesync_save", serde_json::json!({})),
            ("mergesync_sync", serde_json::json!({"destination":"other"})),
            ("mergesync_sync", serde_json::json!({})),
        ],
    );
    assert_eq!(replies[2]["error"]["code"], -32602);
    assert_eq!(replies[3]["error"]["code"], -32602);
    let response = &replies[4]["result"]["structuredContent"];
    assert_eq!(response["saves"][0]["status"], "SAVED");
    assert!(!response.to_string().contains("private-backup"));
    assert_eq!(fs::read_dir(dest).unwrap().count(), 1);
}
