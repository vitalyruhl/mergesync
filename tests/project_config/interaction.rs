use super::*;
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;

#[test]
fn damaged_profile_is_diagnosed_without_unblocking_tools() {
    let lab = Lab::new();
    lab.init();
    let cfg: Value =
        serde_json::from_str(&lab.success("alpha", &["config", "list", "--json"])).unwrap();
    let path = Path::new(cfg["state"].as_str().unwrap())
        .parent()
        .unwrap()
        .join("config.json");
    for (bytes, expected) in [
        (r#"{"schema":77}"#, "FUTURE_SCHEMA"),
        ("bad", "INVALID_CONFIG"),
        (r#"{"schema":1}"#, "MISSING_FIELD"),
    ] {
        fs::write(&path, bytes).unwrap();
        let check: Value =
            serde_json::from_str(&lab.success("alpha", &["config", "check", "--json"])).unwrap();
        assert_eq!(check["reason"], expected);
        let replies = super::mcp::rpc(
            &lab,
            "alpha",
            true,
            &[
                ("mergesync_config_check", json!({})),
                ("mergesync_sync", json!({})),
            ],
        );
        assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 1);
        assert_eq!(replies[2]["result"]["structuredContent"], check);
        assert_eq!(replies[3]["error"]["code"], -32602);
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
    }
}

#[test]
fn clean_parity_and_structured_fallback() {
    let lab = Lab::new();
    lab.init();
    let replies = super::mcp::rpc(
        &lab,
        "alpha",
        false,
        &[
            ("mergesync_clean_scan", json!({})),
            ("mergesync_clean_preview", json!({})),
            ("mergesync_config_check", json!({"ask":true})),
            ("mergesync_clean_apply", json!({})),
            ("mergesync_clean_scan", json!({"root":"src"})),
        ],
    );
    for (idx, cmd) in ["scan", "preview"].iter().enumerate() {
        let cli: Value =
            serde_json::from_str(&lab.success("alpha", &["clean", cmd, "--json"])).unwrap();
        assert_eq!(replies[idx + 2]["result"]["structuredContent"], cli);
    }
    assert_eq!(
        replies[4]["result"]["structuredContent"]["decision_required"],
        true
    );
    for r in &replies[5..] {
        assert_eq!(r["error"]["code"], -32602);
    }
}

#[test]
fn forms_are_advisory_for_legacy_and_modern_clients() {
    let lab = Lab::new();
    lab.init();
    let old = lab.success("alpha", &["config", "list", "--json"]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_mergesync-mcp"))
        .current_dir(lab.dir("alpha"))
        .env("MERGESYNC_HOME", lab.dir("local-home"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    let mut rpc = |msg: Value| -> Value {
        writeln!(input, "{msg}").unwrap();
        line.clear();
        assert!(output.read_line(&mut line).unwrap() > 0);
        serde_json::from_str(&line).unwrap()
    };
    let meta = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"test","version":"1"},"io.modelcontextprotocol/clientCapabilities":{"elicitation":{"form":{}}}});
    let info =
        rpc(json!({"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":meta}}));
    assert_eq!(info["result"]["resultType"], "complete");
    // Discovery and tool lists depend on the launching profile and local grants.
    let listing =
        rpc(json!({"jsonrpc":"2.0","id":12,"method":"tools/list","params":{"_meta":meta}}));
    for response in [&info, &listing] {
        assert_eq!(response["result"]["ttlMs"], 0);
        assert_eq!(response["result"]["cacheScope"], "private");
    }
    assert_eq!(
        info["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "mergesync-mcp"
    );
    assert!(
        listing["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "mergesync_config_check")
    );
    let mut params = json!({"name":"mergesync_config_check","arguments":{"ask":true},"_meta":meta});
    let ask = rpc(json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":params}));
    assert_eq!(
        ask["result"]["inputRequests"]["selection"]["method"],
        "elicitation/create"
    );
    params["requestState"] = ask["result"]["requestState"].clone();
    params["inputResponses"] =
        json!({"selection":{"action":"accept","content":{"choice":"include"}}});
    let reply = rpc(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":params}));
    assert_eq!(
        reply["result"]["structuredContent"]["choice"], "include",
        "{reply}"
    );
    assert_eq!(reply["result"]["structuredContent"]["applied"], false);
    let retry = rpc(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":params}));
    assert_eq!(retry["result"], reply["result"]);
    let mut other = params.clone();
    other["inputResponses"] = json!({"selection":{"action":"decline"}});
    let declined = rpc(json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":other}));
    assert_eq!(declined["result"]["structuredContent"]["choice"], "cancel");
    for answer in [
        json!({"action":"accept"}),
        json!({"action":"accept","content":{"choice":"unknown"}}),
        json!({"action":"cancel","content":{"choice":"include"}}),
    ] {
        other["inputResponses"]["selection"] = answer;
        let malformed = rpc(json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":other}));
        assert_eq!(malformed["error"]["code"], -32602);
    }
    other["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("unknown");
    let unsupported = rpc(json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":other}));
    assert_eq!(unsupported["error"]["code"], -32022);
    fs::write(lab.dir("alpha/notes/sub/file.md"), "changed").unwrap();
    let changed = rpc(json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":params}));
    assert_eq!(changed["error"]["code"], -32602);
    params["requestState"] = json!("stale");
    let denied = rpc(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":params}));
    assert_eq!(denied["error"]["code"], -32602);
    let init = rpc(
        json!({"jsonrpc":"2.0","id":5,"method":"initialize","params":{"clientInfo":{"name":"test","version":"1"},"protocolVersion":"2025-11-25","capabilities":{"elicitation":{"form":{}}}}}),
    );
    assert_eq!(init["id"], 5);
    // Send the notification and call on separate lines, then answer the server's request.
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"mergesync_config_check","arguments":{"ask":true}}})).unwrap();
    line.clear();
    output.read_line(&mut line).unwrap();
    let form: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(form["method"], "elicitation/create");
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":form["id"],"result":{"action":"cancel"}})
    )
    .unwrap();
    line.clear();
    output.read_line(&mut line).unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(reply["id"], 6);
    assert_eq!(reply["result"]["structuredContent"]["choice"], "cancel");
    // An abandoned caller must not keep the form slot or route a late reply to the next call.
    let ask = |id: u32| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"mergesync_config_check","arguments":{"ask":true}}});
    writeln!(input, "{}", ask(14)).unwrap();
    line.clear();
    output.read_line(&mut line).unwrap();
    let pending: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(pending["method"], "elicitation/create");
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":14}})
    )
    .unwrap();
    writeln!(input,"{}",json!({"jsonrpc":"2.0","id":pending["id"],"result":{"action":"accept","content":{"choice":"include"}}})).unwrap();
    writeln!(input, "{}", ask(15)).unwrap();
    line.clear();
    output.read_line(&mut line).unwrap();
    let next: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(next["method"], "elicitation/create");
    assert_ne!(next["id"], pending["id"]);
    drop(input);
    line.clear();
    assert_eq!(output.read_line(&mut line).unwrap(), 0);
    assert!(child.wait().unwrap().success());
    assert_eq!(lab.success("alpha", &["config", "list", "--json"]), old);
}
