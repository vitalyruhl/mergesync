use super::*;

#[test]
fn permission_denial_includes_actionable_context_without_paths() {
    let error = mergesync::Error::Setup {
        operation: "create",
        role: "profile",
        cause: Box::new(
            std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "sensitive-private-location",
            )
            .into(),
        ),
    };
    let report = error.diagnostic();
    assert_eq!(report["error"], "IO_ERROR");
    assert_eq!(report["kind"], "PermissionDenied");
    assert_eq!(report["operation"], "create");
    assert_eq!(report["role"], "profile");
    assert!(report["next"].as_str().unwrap().contains("MERGESYNC_HOME"));
    assert!(!report.to_string().contains("sensitive-private-location"));
}

#[test]
fn init_plans_then_creates_only_missing_directories() {
    let lab = Lab::new();
    let mut args = vec![
        "init",
        "--id",
        "demo",
        "--root",
        "notes",
        "--root",
        "New/Child",
        "--json",
        "--dry-run",
    ];
    let report: Value = serde_json::from_str(&lab.success("alpha", &args)).unwrap();
    assert_eq!(report["home_source"], "MERGESYNC_HOME");
    assert_eq!(report["missing"], serde_json::json!(["New", "New/Child"]));
    assert!(!lab.dir("alpha/New").exists());
    assert!(!lab.dir("local-home").exists());
    args.pop();
    lab.success("alpha", &args);
    assert!(lab.dir("alpha/New/Child").is_dir());
    assert_eq!(
        fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(),
        b"client A"
    );
    assert_eq!(fs::read(lab.dir("alpha/.syncignore")).unwrap(), b"*.tmp\n");
    fs::remove_dir(lab.dir("alpha/New/Child")).unwrap();
    assert!(
        !lab.run(
            "alpha",
            &["status", "--project", ".", "--root", "New/Child"]
        )
        .status
        .success()
    );
    assert!(!lab.dir("alpha/New/Child").exists());
}

#[test]
fn invalid_later_root_prevents_earlier_creation() {
    let lab = Lab::new();
    for invalid in [
        "z/../x",
        "z/.ssh",
        "z/.git",
        "z/",
        "notes/sub/file.md",
        "Notes/Sub",
        "a/foo",
        "z/.syncignore",
    ] {
        let out = lab.run("alpha", &["init", "--root", "A/First", "--root", invalid]);
        assert!(!out.status.success(), "{invalid}");
        assert!(!lab.dir("alpha/A").exists());
        assert!(!lab.dir("local-home").exists());
    }
}

#[test]
fn io_diagnostic_names_role_without_private_path() {
    let lab = Lab::new();
    fs::write(lab.dir("local-home"), b"occupied").unwrap();
    let out = lab.run("alpha", &["init", "--root", "notes", "--json"]);
    assert!(!out.status.success());
    let msg = String::from_utf8(out.stderr).unwrap();
    let error: Value = serde_json::from_str(&msg).unwrap();
    assert_eq!(error["role"], "profile");
    assert!(error["operation"].is_string() && error["next"].is_string());
    assert!(!msg.contains("local-home"));
}

#[test]
fn invite_preflight_and_verified_restore() {
    let lab = Lab::new();
    let archive = lab.dir("exchange");
    let target = archive.to_str().unwrap();
    lab.success("alpha", &["init", "--id", "demo", "--root", "notes"]);
    lab.success("alpha", &["remote", "add", "origin", target, "--init"]);
    lab.success("alpha", &["sync"]);
    let invite = lab.success("alpha", &["invite", "create", "--json"]);
    assert!(!invite.contains("local-home") && !invite.contains("exchange"));
    let file = lab.dir("invite.json");
    fs::write(&file, &invite).unwrap();
    fs::remove_dir(lab.dir("beta/notes")).unwrap();
    fs::remove_file(lab.dir("beta/.syncignore")).unwrap();
    let mut args = vec![
        "join",
        file.to_str().unwrap(),
        "--target",
        target,
        "--dry-run",
        "--json",
    ];
    let report: Value = serde_json::from_str(&lab.success("beta", &args)).unwrap();
    let token = report["expect"].as_str().unwrap();
    assert_eq!(
        report["invitation"]["public_key"],
        serde_json::from_str::<Value>(&invite).unwrap()["public_key"]
    );
    let bundle = fs::read_dir(&archive)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|s| s.to_str()) == Some("bundle"))
        .unwrap();
    let held = lab.dir("held");
    fs::rename(&bundle, &held).unwrap();
    let err = lab.run("beta", &args);
    assert!(!err.status.success());
    let message: Value = serde_json::from_slice(&err.stderr).unwrap();
    assert_eq!(message["role"], "archive");
    fs::rename(&held, &bundle).unwrap();
    assert!(!lab.dir("beta/notes").exists() && !lab.dir("beta/.syncignore").exists());
    args.truncate(4);
    args.extend(["--expect", "wrong", "--json"]);
    assert!(!lab.run("beta", &args).status.success());
    assert!(!lab.dir("beta/notes").exists());
    args[5] = token;
    fs::write(lab.dir("beta/.syncignore"), b"*.tmp\r\n").unwrap();
    assert!(!lab.run("beta", &args).status.success());
    assert!(!lab.dir("beta/notes").exists());
    fs::remove_file(lab.dir("beta/.syncignore")).unwrap();
    let result: Value = serde_json::from_str(&lab.success("beta", &args)).unwrap();
    assert_eq!(result["public_key"].as_str().unwrap().len(), 64);
    assert_eq!(result["revision"], 1);
    assert_eq!(result["peer_authorization"], "unconfirmed");
    assert_ne!(result["public_key"], report["invitation"]["public_key"]);
    assert_eq!(
        fs::read(lab.dir("beta/notes/sub/file.md")).unwrap(),
        b"client A"
    );
    assert_eq!(fs::read(lab.dir("beta/.syncignore")).unwrap(), b"*.tmp\n");
    assert!(!lab.run("beta", &args).status.success());
    assert_eq!(
        result["public_key"],
        serde_json::from_str::<Value>(&lab.success("beta", &["signing", "status", "--json"]))
            .unwrap()["public_key"]
    );
}
