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
