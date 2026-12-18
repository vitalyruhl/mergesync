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
