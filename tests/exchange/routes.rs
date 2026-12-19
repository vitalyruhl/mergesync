use super::*;
use serde_json::json;

fn fixture() -> Lab {
    let lab = Lab::new();
    lab.init();
    let first = lab.publish();
    let mut routes = vec![json!({"name":"author","state":lab.path("writer")})];
    for name in ["alpha", "beta"] {
        let inbox = format!("{name}-in");
        let target = lab.path(&format!("{name}-out"));
        fs::create_dir(&target).unwrap();
        fs::create_dir(lab.path(&inbox)).unwrap();
        fs::copy(
            lab.path("relay/00000001.json"),
            lab.path(&format!("{inbox}/00000001.json")),
        )
        .unwrap();
        lab.ok(
            "trust",
            name,
            &[
                ("--project", "example"),
                ("--exchange", &inbox),
                ("--public-key", first["public_key"].as_str().unwrap()),
                ("--head", first["head"].as_str().unwrap()),
            ],
        );
        routes.push(json!({"name":name,"state":lab.path(name),"target":target}));
    }
    fs::write(
        lab.path("routes.json"),
        json!({"routes":routes}).to_string(),
    )
    .unwrap();
    lab
}

#[test]
fn cli_routes_require_explicit_role_and_destination() {
    let lab = fixture();
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mergesync"))
            .current_dir(lab.0.path())
            .env("MERGESYNC_HOME", lab.path("unsynced"))
            .arg("routes")
            .arg(lab.path("routes.json"))
            .args(args)
            .arg("--json")
            .output()
            .unwrap()
    };
    let list = call(&["list"]);
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&list.stdout).unwrap()["routes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    for args in [
        &["receive"][..],
        &["receive", "other"],
        &["receive", "author"],
        &["receive", "alpha", "--to", "other"],
        &["preview", "alpha"],
        &["publish", "beta", "--expect", "x"],
    ] {
        assert!(!call(args).status.success());
    }
    let status = || {
        let out = call(&["status"]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    assert_eq!(status()["routes"][1]["local"], 0);
    assert_eq!(status()["routes"][1]["available"], 1);
    assert!(call(&["receive", "alpha"]).status.success());
    assert_eq!(status()["routes"][1]["status"], "CURRENT");
    assert_eq!(
        fs::read(lab.path("alpha-out/00000001/topic/note.md")).unwrap(),
        b"first\r\n"
    );
    assert!(!lab.path("beta-out/00000001").exists());
    fs::write(lab.path("alpha-out/00000001/topic/note.md"), "edit").unwrap();
    assert!(status()["routes"][1]["error"].is_string());
    assert_eq!(status()["routes"][2]["status"], "UPDATE_AVAILABLE");
    let preview = call(&["preview", "author"]);
    let p: Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert!(
        call(&[
            "publish",
            "author",
            "--expect",
            p["review"].as_str().unwrap()
        ])
        .status
        .success()
    );
    assert!(!lab.path("unsynced").exists());
}

#[cfg(feature = "mcp")]
#[test]
fn mcp_routes_never_offer_publish_or_ordinary_transfers() {
    use std::{io::Write, process::Stdio};
    let lab = fixture();
    for allow in [false, true] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mergesync-mcp"));
        cmd.current_dir(lab.0.path())
            .env("MERGESYNC_HOME", lab.path("unsynced"))
            .arg("--routes")
            .arg(lab.path("routes.json"));
        if allow {
            cmd.arg("--allow-receive");
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut messages = vec![
            json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        ];
        for (i, (tool, args)) in [
            ("route_status", json!({})),
            ("verify", json!({"name":"alpha"})),
            ("receive", json!({"name":"beta"})),
            ("publish", json!({"name":"author"})),
            ("receive", json!({"name":"alpha","to":"x"})),
            ("receive", json!({"name":"author"})),
            ("receive", json!({"name":"missing"})),
            ("sync", json!({})),
        ]
        .into_iter()
        .enumerate()
        {
            messages.push(json!({"jsonrpc":"2.0","id":i+2,"method":"tools/call","params":{"name":format!("mergesync_{tool}"),"arguments":args}}));
        }
        for m in messages {
            writeln!(input, "{m}").unwrap();
        }
        drop(input);
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let s = String::from_utf8(out.stdout).unwrap();
        assert!(!s.contains("PRIVATE_CONTENT") && !s.contains("publisher.key"));
        let replies: Vec<Value> = s
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(replies.len(), 10);
        assert_eq!(
            replies[1]["result"]["tools"].as_array().unwrap().len(),
            if allow { 4 } else { 3 }
        );
        assert_eq!(
            replies[2]["result"]["structuredContent"]["routes"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            replies[2]["result"]["structuredContent"]["routes"][1]["available"],
            1
        );
        assert_eq!(replies[3]["result"]["structuredContent"]["revision"], 1);
        assert_eq!(replies[4]["result"]["isError"] == false, allow);
        for m in &replies[5..] {
            assert!(m.get("error").is_some() || m["result"]["isError"] == true);
        }
        assert_eq!(lab.path("beta-out/00000001/topic/note.md").exists(), allow);
        assert!(!lab.path("alpha-out/00000001").exists());
        assert!(!lab.path("unsynced").exists());
    }
}
