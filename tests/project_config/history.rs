use super::*;
use serde_json::json;

fn history(lab: &Lab, args: &[&str]) -> Value {
    let mut cmd = vec!["history", "--json"];
    cmd.extend(args);
    serde_json::from_str(&lab.success("alpha", &cmd)).unwrap()
}

#[test]
fn revision_times_filters_and_comparison() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["sync"]);
    fs::write(lab.dir("alpha/notes/sub/file.md"), "edited").unwrap();
    lab.success("alpha", &["sync"]);
    let log = history(&lab, &[]);
    for field in ["captured_at", "published_at"] {
        let t = log[0][field].as_str().expect("UTC revision timestamp");
        assert!(t.ends_with('Z'));
        assert_eq!(
            history(&lab, &["--since", t, "--time-field", field, "--limit", "1"]),
            json!([log[0]])
        );
        assert_eq!(
            history(&lab, &["--until", &t[..10], "--time-field", field]),
            log
        );
        assert_eq!(
            history(&lab, &["--until", t, "--time-field", field])
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["revision"] == 2),
            None
        );
    }
    assert_eq!(history(&lab, &["--last", "2", "weeks"]), log);
    assert_eq!(history(&lab, &["--last", "3 hours"]), log);
    assert_eq!(history(&lab, &["--last", "3h"]), log);
    assert_eq!(
        history(&lab, &["--since", "2000-01-01", "--until", "2000-01-01"]),
        json!([])
    );
    assert_eq!(
        history(&lab, &["--revision", "1"])["changes"]["added"],
        json!(["notes/sub/file.md"])
    );
    assert_eq!(
        history(&lab, &["--compare", "1", "2"])["changes"]["modified"],
        json!(["notes/sub/file.md"])
    );
    for args in [
        vec!["--last", "0h"],
        vec!["--last", "1 week", "--until", "2025-01-01"],
        vec!["--last", "9999999999999999999w"],
        vec!["--limit", "0"],
        vec!["--since", "2026-02-29"],
        vec!["--since", "2026-01-02", "--until", "2026-01-01"],
        vec!["--revision", "0"],
        vec!["--compare", "1", "3"],
    ] {
        let mut cmd = vec!["history"];
        cmd.extend(args);
        assert!(!lab.run("alpha", &cmd).status.success(), "{cmd:?}");
    }
}

#[test]
fn revision_times_legacy_archive_keeps_receipt_and_unknown_publication() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["sync"]);
    let path = lab.dir("exchange/0000000000000001.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let captured = manifest["captured_at"].clone();
    manifest["schema"] = json!(1);
    for field in ["captured_at", "published_at"] {
        manifest.as_object_mut().unwrap().remove(field);
    }
    let legacy = serde_json::to_vec(&manifest).unwrap();
    fs::write(&path, &legacy).unwrap();
    lab.success(
        "beta",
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
    lab.success("beta", &["restore"]);
    let log: Value = serde_json::from_str(&lab.success("beta", &["log", "--json"])).unwrap();
    assert!(log[0]["captured_at"].is_string());
    assert_eq!(log[0]["captured_at"], captured);
    assert!(log[0]["published_at"].is_null());
    fs::write(lab.dir("beta/notes/n"), "new").unwrap();
    lab.success("beta", &["sync"]);
    let filtered: Value = serde_json::from_str(&lab.success(
        "beta",
        &[
            "log",
            "--json",
            "--time-field",
            "published_at",
            "--last",
            "1d",
        ],
    ))
    .unwrap();
    assert_eq!(filtered.as_array().unwrap().len(), 1);
    assert_eq!(filtered[0]["revision"], 2);
    assert_eq!(fs::read(path).unwrap(), legacy);
}

#[test]
fn offline_capture_time_survives_later_publication() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["sync"]);
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    fs::write(lab.dir("alpha/notes/sub/file.md"), "offline").unwrap();
    assert!(!lab.run("alpha", &["sync"]).status.success());
    let state = switch::state(&lab);
    let journal: Value =
        serde_json::from_slice(&fs::read(state.join("journal.json")).unwrap()).unwrap();
    let source = journal["pending"][0]["commit"].as_str().unwrap();
    let git = Command::new("git")
        .current_dir(state.join("history.git"))
        .args(["show", "-s", "--format=%ct", source])
        .output()
        .unwrap();
    assert!(git.status.success());
    let seconds = String::from_utf8(git.stdout)
        .unwrap()
        .trim()
        .parse::<i64>()
        .unwrap();
    fs::rename(lab.dir("offline"), lab.dir("exchange")).unwrap();
    lab.success("alpha", &["sync"]);
    let entry = &history(&lab, &["--limit", "1"])[0];
    assert_eq!(entry["revision"], 2);
    assert_eq!(
        entry["captured_at"],
        json!(chrono::DateTime::from_timestamp(seconds, 0).unwrap())
    );
    assert!(entry["published_at"].is_string());
    let path = lab.dir("exchange/0000000000000002.json");
    let mut broken: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    broken.as_object_mut().unwrap().remove("captured_at");
    fs::write(path, serde_json::to_vec(&broken).unwrap()).unwrap();
    assert!(!lab.run("alpha", &["history"]).status.success());
}
