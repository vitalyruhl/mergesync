use super::*;
use serde_json::json;

fn data(l: &Lab, who: &str, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    serde_json::from_str(&l.success(who, &args)).unwrap()
}

#[test]
fn explicit_author_is_a_label_and_preserves_wire_format() {
    let l = Lab::new();
    l.init();
    l.success("alpha", &["sync"]);
    let old = fs::read(l.dir("exchange/0000000000000001.json")).unwrap();
    let config = data(&l, "alpha", &["config", "list"]);
    let args = [
        "identity",
        "set",
        "--username",
        "Alex",
        "--email",
        "alex@example.invalid",
        "--agent",
        "Editor",
        "--device",
        "Desk",
    ];
    l.success("alpha", &args);
    assert_eq!(config, data(&l, "alpha", &["config", "list"]));
    fs::write(l.dir("alpha/notes/sub/file.md"), "second").unwrap();
    l.success("alpha", &["sync"]);
    let entry = data(&l, "alpha", &["history", "--revision", "2"]);
    assert_eq!(entry["author"]["name"], "Alex");
    assert_eq!(entry["source_commit"], entry["commit"]);
    assert_eq!(entry["author"]["device"], "Desk");
    assert_eq!(entry["author"]["agent"], "Editor");
    assert!(entry["signer"].is_null());
    let log = data(&l, "alpha", &["history"]);
    assert_eq!(log[0]["author"], entry["author"]);
    assert!(log[1]["author"].is_null());
    assert_eq!(
        fs::read(l.dir("exchange/0000000000000001.json")).unwrap(),
        old
    );
    let r: Value =
        serde_json::from_slice(&fs::read(l.dir("exchange/0000000000000002.json")).unwrap())
            .unwrap();
    assert_eq!(r["schema"], 2);
    assert!(r.get("author").is_none());
    let out = Command::new("git")
        .current_dir(Path::new(config["state"].as_str().unwrap()).join("history.git"))
        .args([
            "show",
            "-s",
            "--format=%an|%ae|%cn",
            r["commit"].as_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        "Alex|alex@example.invalid|Alex"
    );
    l.success("alpha", &["identity", "clear"]);
    let audit = data(&l, "alpha", &["audit"]);
    let change = audit["events"].as_array().unwrap().last().unwrap();
    assert_eq!(change["operation"], "identity.clear");
    assert_eq!(change["before"]["name"], "Alex");
    assert!(change["after"].is_null());
    assert!(data(&l, "alpha", &["identity", "show"])["author"].is_null());
    assert_eq!(
        data(&l, "alpha", &["history"])[0]["author"],
        entry["author"]
    );
}

#[test]
fn shortcut_and_preview_are_explicit_and_private_by_default() {
    let l = Lab::new();
    let mut command = Command::new(env!("CARGO_BIN_EXE_mergesync"));
    let out = command
        .current_dir(l.dir("alpha"))
        .env("MERGESYNC_HOME", l.dir("local-home"))
        .env("USERNAME", "Taylor")
        .env("USER", "Taylor")
        .env("COMPUTERNAME", "LabPC")
        .env("HOSTNAME", "LabPC")
        .args([
            "init",
            "--id",
            "lab",
            "--root",
            "notes",
            "--username",
            "@LocalUser",
            "--agent",
            "Tool",
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let p: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(p["author"]["name"], "Taylor");
    assert_eq!(p["author"]["device"], "LabPC");
    assert_eq!(p["author"]["email"], "mergesync@localhost");
    assert!(!l.dir("local-home").exists());
    for name in ["@unknown", "Bob\nAgent", "bad<name>", "name\r\nfake"] {
        assert!(
            !l.run("alpha", &["init", "--username", name])
                .status
                .success()
        );
    }
    assert!(!l.dir("local-home").exists());
    l.success(
        "alpha",
        &[
            "init",
            "--id",
            "demo",
            "--username",
            "Taylor",
            "--device",
            "Station",
        ],
    );
    let who = data(&l, "alpha", &["identity", "show"]);
    assert_eq!(who["author"]["name"], "Taylor");
    assert_eq!(who["author"]["device"], "Station");
    assert!(
        !l.run(
            "alpha",
            &["identity", "set", "--username", "bad", "--email", "--bad"]
        )
        .status
        .success()
    );
    assert_eq!(data(&l, "alpha", &["identity", "show"]), who);
}

#[test]
fn pending_snapshot_preserves_the_original_label() {
    let l = Lab::new();
    l.init();
    l.success("alpha", &["sync"]);
    l.success("alpha", &["identity", "set", "--username", "First"]);
    fs::rename(l.dir("exchange"), l.dir("offline")).unwrap();
    fs::write(l.dir("alpha/notes/sub/file.md"), "offline").unwrap();
    l.run("alpha", &["sync"]);
    l.success("alpha", &["identity", "set", "--username", "Next"]);
    fs::rename(l.dir("offline"), l.dir("exchange")).unwrap();
    l.success("alpha", &["sync"]);
    assert_eq!(
        data(&l, "alpha", &["history", "--revision", "2"])["author"]["name"],
        "First"
    );
}

#[test]
fn same_display_name_does_not_authorize_another_signer() {
    let l = Lab::new();
    for who in ["alpha", "beta"] {
        l.success(
            who,
            &[
                "init",
                "--id",
                "lab",
                "--root",
                "notes",
                "--username",
                "Alex",
                "--agent",
                who,
            ],
        );
    }
    let archive = l.dir("exchange");
    let remote = archive.to_str().unwrap();
    l.success("alpha", &["remote", "add", "origin", remote, "--init"]);
    l.success("alpha", &["sync"]);
    let a = data(&l, "alpha", &["signing", "status"]);
    l.success(
        "beta",
        &[
            "signing",
            "join",
            a["archive"].as_str().unwrap(),
            "1",
            a["head"].as_str().unwrap(),
            a["public_key"].as_str().unwrap(),
        ],
    );
    l.success("beta", &["remote", "add", "origin", remote]);
    l.success("beta", &["restore"]);
    let b = data(&l, "beta", &["signing", "status"]);
    fs::write(l.dir("beta/notes/sub/file.md"), "from another device").unwrap();
    l.success("beta", &["sync"]);
    assert!(
        String::from_utf8_lossy(&l.run("alpha", &["pull"]).stderr).contains("UNTRUSTED_SIGNER")
    );
    l.success(
        "alpha",
        &["signing", "trust", b["public_key"].as_str().unwrap()],
    );
    let rows = data(&l, "alpha", &["history"]);
    assert_eq!(rows[0]["author"]["name"], "Alex");
    assert_eq!(rows[1]["author"]["name"], "Alex");
    assert_eq!(rows[0]["author"]["agent"], "beta");
    assert_ne!(rows[0]["signer"], rows[1]["signer"]);
    assert_eq!(rows[0]["signer"], b["public_key"]);
    let short = l.success("alpha", &["log", "--short"]);
    assert!(short.contains(b["public_key"].as_str().unwrap()));
    assert!(short.contains("Alex"));
    let detail = data(&l, "alpha", &["history", "--revision", "2"]);
    assert_eq!(detail["changes"]["modified"], json!(["notes/sub/file.md"]));
    assert_eq!(detail["author"], rows[0]["author"]);
    #[cfg(feature = "mcp")]
    {
        let messages = mcp::rpc(&l, "alpha", false, &[("mergesync_history", json!({}))]);
        assert!(messages[2].to_string().contains("Alex"), "{messages:?}");
    }
}
