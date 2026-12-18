use super::*;
use serde_json::json;
use std::{io::Write, process::Stdio};

const SERVER: &str = env!("CARGO_BIN_EXE_mergesync-mcp");
pub(super) fn rpc(lab: &Lab, cwd: &str, write: bool, calls: &[(&str, Value)]) -> Vec<Value> {
    let mut cmd = Command::new(SERVER);
    if write {
        cmd.arg("--allow-sync");
    }
    let mut child = cmd
        .current_dir(lab.dir(cwd))
        .env("MERGESYNC_HOME", lab.dir("local-home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut requests = vec![
        json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
    ];
    for (i, (name, args)) in calls.iter().enumerate() {
        requests.push(json!({"jsonrpc":"2.0","id":i+2,"method":"tools/call","params":{"name":name,"arguments":args}}));
    }
    for request in requests {
        writeln!(input, "{request}").unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let responses: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(responses.len(), calls.len() + 2);
    for (i, r) in responses.iter().enumerate() {
        if r["error"]["code"] == -32600 {
            assert!(r["id"].is_null());
        } else {
            assert_eq!(r["id"], i);
        }
    }
    responses
}

fn data(response: &Value) -> &Value {
    &response["result"]["structuredContent"]
}

#[test]
fn pending_cli_effects_require_cli_recovery() {
    let lab = pair();
    let config = lab.success("beta", &["config", "list", "--json"]);
    let cfg: Value = serde_json::from_str(&config).unwrap();
    let state = Path::new(cfg["state"].as_str().unwrap());
    let journal = state.join("journal.json");
    let prior: Value = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
    let local = lab.dir("beta/notes/sub/file.md");
    let original = fs::read(&local).unwrap();
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    lab.success("beta", &["pull", "--force", "--expect", &warning(&lab)]);
    assert!(!local.exists());
    // Reconstruct the durable checkpoint just before the forced empty apply.
    // Use the real empty snapshot captured by the CLI and the pre-reset tree.
    let repo = state.join("history.git");
    let refs = Command::new("git")
        .current_dir(&repo)
        .args([
            "for-each-ref",
            "--format=%(objectname)",
            "refs/mergesync/snapshots/",
        ])
        .output()
        .unwrap();
    let empty = String::from_utf8(refs.stdout)
        .unwrap()
        .lines()
        .find(|oid| {
            Command::new("git")
                .current_dir(&repo)
                .args(["show", &format!("{oid}:snapshot")])
                .output()
                .unwrap()
                .stdout
                == b"[1,\"lab\",[]]\n"
        })
        .unwrap()
        .to_owned();
    let mut j: Value = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
    j["applying"] =
        json!({"before":prior["base"],"commit":empty,"revision":0,"receipt":j["receipt"]});
    fs::create_dir_all(local.parent().unwrap()).unwrap();
    fs::write(&local, &original).unwrap();
    let checkpoint = serde_json::to_vec(&j).unwrap();
    fs::write(&journal, &checkpoint).unwrap();
    let r = rpc(
        &lab,
        "beta",
        true,
        &[("mergesync_sync", json!({})), ("mergesync_pull", json!({}))],
    );
    for msg in &r[2..] {
        assert!(msg.to_string().contains("CLI_REQUIRED"), "{msg}");
    }
    assert_eq!(fs::read(&journal).unwrap(), checkpoint);
    assert_eq!(fs::read(&local).unwrap(), original);
    assert_eq!(lab.success("beta", &["config", "list", "--json"]), config);
    assert!(lab.success("beta", &["sync"]).contains("APPLY_RECOVERED"));
    assert!(!local.exists());
    let r = rpc(&lab, "beta", true, &[("mergesync_sync", json!({}))]);
    assert_eq!(data(&r[2])["revision"], 0);
    let mut reviewed: Value = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
    reviewed["pending"] = json!([{"commit":prior["base"],"events":[],"reviewed":prior["base"]}]);
    let checkpoint = serde_json::to_vec(&reviewed).unwrap();
    fs::write(&journal, &checkpoint).unwrap();
    let r = rpc(&lab, "beta", true, &[("mergesync_sync", json!({}))]);
    assert!(r[2].to_string().contains("CLI_REQUIRED"));
    assert_eq!(fs::read(&journal).unwrap(), checkpoint);
}

#[test]
fn offline_and_conflict_preserve_both_sides() {
    let lab = pair();
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    let path = lab.dir("beta/notes/sub/file.md");
    fs::write(&path, "from beta").unwrap();
    let r = rpc(
        &lab,
        "beta",
        false,
        &[
            ("mergesync_status", json!({})),
            ("mergesync_diff", json!({})),
        ],
    );
    assert_eq!(data(&r[2])["remote"], "OFFLINE");
    assert_eq!(data(&r[3])["modified"], json!(["notes/sub/file.md"]));
    fs::rename(lab.dir("offline"), lab.dir("exchange")).unwrap();
    fs::write(lab.dir("alpha/notes/sub/file.md"), "from alpha").unwrap();
    lab.success("alpha", &["sync"]);
    let r = rpc(
        &lab,
        "beta",
        true,
        &[("mergesync_sync", json!({})), ("mergesync_sync", json!({}))],
    );
    for msg in &r[2..] {
        assert!(msg.to_string().contains("CONFLICT"), "{msg}");
    }
    assert_eq!(fs::read(path).unwrap(), b"from beta");
    assert_eq!(
        fs::read(lab.dir("alpha/notes/sub/file.md")).unwrap(),
        b"from alpha"
    );
}

#[test]
fn read_only_tools_bound_to_configured_selection() {
    let lab = Lab::new();
    lab.init();
    let r = rpc(
        &lab,
        "alpha",
        false,
        &[
            ("mergesync_status", json!({})),
            ("mergesync_diff", json!({})),
            ("mergesync_sync", json!({})),
            ("mergesync_diff", json!({"root":"../"})),
        ],
    );
    assert_eq!(
        r[0]["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(r[1]["result"]["tools"].as_array().unwrap().len(), 2);
    assert_eq!(data(&r[2])["mode"], "UNSIGNED_PLAINTEXT");
    assert_eq!(data(&r[3])["added"], json!(["notes/sub/file.md"]));
    assert!(!r[3].to_string().contains("private.rs"));
    for result in &r[4..] {
        assert_eq!(result["error"]["code"], -32602);
    }
    assert_eq!(fs::read_dir(lab.dir("exchange")).unwrap().count(), 1);
}

#[test]
fn reject_every_cli_override_and_do_not_disclose_restart_token() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["sync"]);
    lab.success("beta", &["init", "--id", "lab"]);
    lab.success("beta", &["add", "notes"]);
    lab.success(
        "beta",
        &[
            "remote",
            "add",
            "origin",
            lab.dir("exchange").to_str().unwrap(),
        ],
    );
    lab.success("beta", &["pull"]);
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    let denied = lab.run("beta", &["sync"]);
    let warning = String::from_utf8(denied.stderr).unwrap();
    let token = warning
        .split("--expect ")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    let r = rpc(
        &lab,
        "beta",
        true,
        &[
            ("mergesync_sync", json!({"force":true,"expect":token})),
            ("mergesync_sync", json!({"state":"fresh"})),
            ("mergesync_sync", json!({"profile":{"root":"elsewhere"}})),
            ("mergesync_resolve", json!({"reviewed":"abc"})),
            ("ms", json!({"args":["pull"]})),
            ("mergesync_init", json!({"dangerous":true})),
            ("mergesync_sync", json!({})),
        ],
    );
    assert_eq!(r[1]["result"]["tools"].as_array().unwrap().len(), 4);
    for result in &r[2..8] {
        assert_eq!(result["error"]["code"], -32602);
    }
    assert!(r[8].to_string().contains("REMOTE_REINITIALIZED"));
    let detail: Value =
        serde_json::from_str(r[8]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(detail["revision"], 0);
    assert!(
        detail["next"]
            .as_str()
            .unwrap()
            .contains("mergesync status")
    );
    assert!(!format!("{r:?}").contains(token));
    assert_eq!(
        fs::read(lab.dir("beta/notes/sub/file.md")).unwrap(),
        b"client A"
    );
}

#[test]
fn diff_limits_paths_and_recovers_after_an_oversized_request() {
    let lab = pair();
    for i in 0..105 {
        fs::write(lab.dir(&format!("beta/notes/{i}.md")), "local").unwrap();
    }
    let r = rpc(
        &lab,
        "beta",
        true,
        &[
            ("mergesync_sync", json!({"command":"x".repeat(65536)})),
            ("mergesync_diff", json!({})),
        ],
    );
    assert_eq!(r[2]["error"]["code"], -32600);
    assert_eq!(data(&r[3])["total"], 105);
    assert_eq!(data(&r[3])["added"].as_array().unwrap().len(), 100);
    assert_eq!(data(&r[3])["truncated"], true);
}

#[test]
fn scoped_sync_discovers_edits_and_propagates_deletions() {
    let lab = Lab::new();
    lab.init();
    let sync = || rpc(&lab, "alpha", true, &[("mergesync_sync", json!({}))]);
    assert_eq!(data(&sync()[2])["revision"], 1);
    fs::write(lab.dir("alpha/notes/sub/new.md"), "new").unwrap();
    assert_eq!(data(&sync()[2])["revision"], 2);
    fs::remove_file(lab.dir("alpha/notes/sub/file.md")).unwrap();
    assert_eq!(data(&sync()[2])["revision"], 3);
    lab.success("beta", &["init", "--id", "lab"]);
    lab.success("beta", &["add", "notes"]);
    lab.success(
        "beta",
        &[
            "remote",
            "add",
            "origin",
            lab.dir("exchange").to_str().unwrap(),
        ],
    );
    let pull = rpc(&lab, "beta", true, &[("mergesync_pull", json!({}))]);
    assert_eq!(data(&pull[2])["revision"], 3);
    assert!(!lab.dir("beta/notes/sub/file.md").exists());
    assert_eq!(fs::read(lab.dir("beta/notes/sub/new.md")).unwrap(), b"new");
}
