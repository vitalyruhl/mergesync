use super::*;
use serde_json::json;
use std::{io::Write, process::Stdio};

const SERVER: &str = env!("CARGO_BIN_EXE_mergesync-mcp");
pub(super) fn rpc(lab: &Lab, cwd: &str, write: bool, calls: &[(&str, Value)]) -> Vec<Value> {
    session(lab, cwd, write, false, calls)
}
fn session(
    lab: &Lab,
    cwd: &str,
    write: bool,
    inspect: bool,
    calls: &[(&str, Value)],
) -> Vec<Value> {
    let mut cmd = Command::new(SERVER);
    if inspect {
        cmd.arg("--allow-inspection");
    }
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
    let blocked = lab.run("beta", &["config", "upgrade", "legacy"]);
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("PENDING_WORK"));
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
    let blocked = lab.run("beta", &["config", "upgrade", "legacy"]);
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("PENDING_WORK"));
    assert_eq!(lab.success("beta", &["config", "list", "--json"]), config);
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
fn missing_root_diagnostic_preserves_code_and_suggests_review() {
    let lab = Lab::new();
    lab.init();
    fs::rename(lab.dir("alpha/notes"), lab.dir("alpha/moved")).unwrap();
    let r = rpc(&lab, "alpha", false, &[("mergesync_diff", json!({}))]);
    let payload: Value =
        serde_json::from_str(r[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["error"], "UNSAFE_PATH");
    assert!(payload["next"].as_str().unwrap().contains("missing"));
    assert!(!lab.dir("alpha/notes").exists());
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
    assert_eq!(r[1]["result"]["tools"].as_array().unwrap().len(), 10);
    assert_eq!(data(&r[2])["mode"], "UNSIGNED_PLAINTEXT");
    assert_eq!(data(&r[3])["added"], json!(["notes/sub/file.md"]));
    assert!(!r[3].to_string().contains("private.rs"));
    for result in &r[4..] {
        assert_eq!(result["error"]["code"], -32602);
    }
    assert_eq!(fs::read_dir(lab.dir("exchange")).unwrap().count(), 1);
}

#[test]
fn coverage_and_deletion_warnings_are_local_and_match_the_cli() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["sync"]);
    fs::remove_file(lab.dir("alpha/notes/sub/file.md")).unwrap();
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    let r = rpc(
        &lab,
        "alpha",
        false,
        &[
            ("mergesync_coverage", json!({})),
            ("mergesync_diff", json!({})),
        ],
    );
    let cli: Value = serde_json::from_str(&lab.success("alpha", &["coverage", "--json"])).unwrap();
    assert_eq!(&cli, data(&r[2]));
    assert_eq!(cli["review_only"], true);
    assert_eq!(cli["deleted"], 1);
    let diff: Value = serde_json::from_str(&lab.success("alpha", &["diff", "--json"])).unwrap();
    assert_eq!(diff["warning"], "DELETION_ONLY");
    assert_eq!(data(&r[3])["warning"], diff["warning"]);
    assert!(!lab.dir("exchange").exists());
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
    assert_eq!(r[1]["result"]["tools"].as_array().unwrap().len(), 12);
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

#[test]
fn revision_times_mcp_scoped_history_and_inspection() {
    let lab = Lab::new();
    lab.init();
    lab.success(
        "alpha",
        &[
            "save",
            "notes",
            lab.dir("copies").to_str().unwrap(),
            "--always",
        ],
    );
    lab.success("alpha", &["sync"]);
    fs::remove_file(lab.dir("alpha/notes/sub/file.md")).unwrap();
    fs::write(lab.dir("alpha/notes/new"), "second").unwrap();
    lab.success("alpha", &["sync"]);
    let file = (
        "mergesync_read_file",
        json!({"revision":1,"path":"notes/sub/file.md"}),
    );
    let inspect = ("mergesync_inspect", json!({"revision":1}));
    let r = rpc(
        &lab,
        "alpha",
        true,
        &[
            (
                "mergesync_history",
                json!({"last":"2 weeks","time_field":"published_at","limit":1}),
            ),
            ("mergesync_revision", json!({"revision":2})),
            ("mergesync_compare", json!({"from":2,"to":1})),
            ("mergesync_saves", json!({})),
            file.clone(),
            inspect.clone(),
            ("mergesync_history", json!({"root":"src"})),
            ("mergesync_history", json!({"limit":0})),
        ],
    );
    assert_eq!(data(&r[2])["entries"][0]["revision"], 2);
    assert_eq!(data(&r[2])["entries"].as_array().unwrap().len(), 1);
    assert_eq!(
        data(&r[3])["changes"]["deleted"],
        json!(["notes/sub/file.md"])
    );
    assert_eq!(data(&r[4])["changes"]["deleted"], json!(["notes/new"]));
    assert_eq!(data(&r[5])["rules"][0]["source"], "notes");
    assert_eq!(data(&r[5])["rules"][0]["status"], "SAVED");
    assert!(!r[5].to_string().contains("copies"));
    for denied in &r[6..] {
        assert_eq!(denied["error"]["code"], -32602);
    }
    let r = session(
        &lab,
        "alpha",
        false,
        true,
        &[
            file,
            inspect,
            (
                "mergesync_read_file",
                json!({"revision":1,"path":"../src/private.rs"}),
            ),
            ("mergesync_inspect", json!({"to":"override"})),
        ],
    );
    assert_eq!(data(&r[2])["content"], "client A");
    let temp = PathBuf::from(data(&r[3])["path"].as_str().unwrap());
    assert!(temp.starts_with(std::env::temp_dir()));
    assert_eq!(
        fs::read(temp.join("notes/sub/file.md")).unwrap(),
        b"client A"
    );
    fs::remove_dir_all(temp).unwrap();
    assert!(r[4]["result"]["isError"] == true || r[4]["error"]["code"] == -32602);
    assert_eq!(r[5]["error"]["code"], -32602);
    assert!(!lab.dir("alpha/notes/sub/file.md").exists());
    assert_eq!(fs::read(lab.dir("alpha/notes/new")).unwrap(), b"second");
}

#[test]
fn inspection_rejects_binary_large_and_unselected_content() {
    let lab = Lab::new();
    lab.init();
    fs::write(lab.dir("alpha/notes/large.md"), vec![b'a'; 24 * 1024 + 1]).unwrap();
    fs::write(lab.dir("alpha/notes/binary"), [0, 255]).unwrap();
    lab.success("alpha", &["sync"]);
    let calls = ["notes/large.md", "notes/binary", "src/private.rs"]
        .map(|path| ("mergesync_read_file", json!({"revision":1,"path":path})));
    let r = session(&lab, "alpha", false, true, &calls);
    for (reply, code) in r[2..]
        .iter()
        .zip(["RESULT_TOO_LARGE", "NOT_TEXT", "UNKNOWN_FILE"])
    {
        assert_eq!(reply["result"]["isError"], true);
        assert!(reply.to_string().contains(code));
    }
}
