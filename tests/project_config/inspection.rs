use super::{
    switch::{refused, snapshot, state},
    *,
};

#[test]
fn inspect_old_revision_in_unique_disposable_dirs_without_touching_live_state() {
    let lab = pair();
    let file = lab.dir("alpha/notes/sub/file.md");
    fs::write(&file, b"second").unwrap();
    lab.success("alpha", &["sync"]);
    fs::write(&file, b"unsaved").unwrap();
    let temp = lab.dir("scratch");
    fs::create_dir(&temp).unwrap();
    let before = snapshot(lab.0.path());
    let mut paths = Vec::new();
    for _ in 0..2 {
        let out = Command::new(env!("CARGO_BIN_EXE_mergesync"))
            .current_dir(lab.dir("alpha/src"))
            .env("MERGESYNC_HOME", lab.dir("local-home"))
            .env("TMPDIR", &temp)
            .env("TEMP", &temp)
            .env("TMP", &temp)
            .args(["restore", "--temp", "--revision", "1", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["revision"], 1);
        assert_eq!(report["files"], 1);
        let path = PathBuf::from(report["path"].as_str().unwrap());
        assert_eq!(path.parent(), Some(temp.as_path()));
        assert_eq!(snapshot(&path).len(), 1);
        assert_eq!(
            fs::read(path.join("notes/sub/file.md")).unwrap(),
            b"client A"
        );
        paths.push(path);
    }
    assert_ne!(paths[0], paths[1]);
    for path in paths {
        fs::remove_dir_all(path).unwrap();
    }
    assert_eq!(fs::read_dir(temp).unwrap().count(), 0);
    assert_eq!(snapshot(lab.0.path()), before);
}

#[test]
fn inspect_to_named_directory_preserves_dirty_and_fresh_clients() {
    let lab = pair();
    fs::write(lab.dir("beta/notes/sub/file.md"), b"from B").unwrap();
    lab.success("beta", &["sync"]);
    fs::write(lab.dir("alpha/notes/sub/file.md"), b"private").unwrap();
    let before = snapshot(lab.0.path());
    let dst = lab.dir("review folder");
    let args = ["restore", "--to", dst.to_str().unwrap()];
    let msg = lab.success("alpha", &args);
    assert!(msg.contains(dst.to_str().unwrap()), "{msg}");
    assert_eq!(fs::read(dst.join("notes/sub/file.md")).unwrap(), b"from B");
    refused(&lab, &args, "TARGET_NOT_EMPTY");
    fs::remove_dir_all(dst).unwrap();
    assert_eq!(snapshot(lab.0.path()), before);
    lab.success(
        "alpha",
        &[
            "restore",
            "--revision",
            "1",
            "--to",
            lab.dir("older-state").to_str().unwrap(),
        ],
    );
    assert_eq!(
        fs::read(lab.dir("older-state/notes/sub/file.md")).unwrap(),
        b"client A"
    );
}

#[test]
fn inspection_rejects_bad_revision_links_overlaps_and_corrupt_history() {
    let lab = pair();
    let dst = lab.dir("outside");
    let path = dst.to_str().unwrap();
    for rev in ["0", "2"] {
        refused(
            &lab,
            &["restore", "--to", path, "--revision", rev],
            "UNKNOWN_REVISION",
        );
    }
    for target in [
        lab.dir("alpha/notes/copy"),
        lab.dir("exchange/copy"),
        state(&lab).join("copy"),
    ] {
        refused(
            &lab,
            &["restore", "--to", target.to_str().unwrap()],
            "UNSAFE_PATH",
        );
        assert!(!target.exists());
    }
    for args in [
        vec!["restore", "--temp", "--to", path],
        vec!["restore", "--temp", "--state", path],
        vec!["restore", "--temp", "--temp"],
        vec!["pull", "--to", path],
    ] {
        assert_eq!(lab.run("alpha", &args).status.code(), Some(2));
    }
    let link = lab.dir("alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(lab.dir("older-state"), &link).unwrap();
    #[cfg(windows)]
    assert!(
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(lab.dir("older-state"))
            .output()
            .unwrap()
            .status
            .success()
    );
    refused(
        &lab,
        &["restore", "--to", link.join("out").to_str().unwrap()],
        "UNSAFE_PATH",
    );
    let bundle = fs::read_dir(lab.dir("exchange"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().unwrap() == "bundle")
        .unwrap();
    fs::write(bundle, b"broken").unwrap();
    refused(&lab, &["restore", "--to", path], "INVALID_HISTORY");
    assert!(!dst.exists());
}
