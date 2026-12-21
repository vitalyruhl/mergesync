use super::*;
use serde_json::json;

fn scan(lab: &Lab) -> Value {
    serde_json::from_str(&lab.success("alpha", &["clean", "scan", "--json"])).unwrap()
}

fn coverage(lab: &Lab) -> Value {
    serde_json::from_str(&lab.success("alpha", &["coverage", "--json"])).unwrap()
}

#[test]
fn omitted_parent_is_counted_once_and_its_contents_are_never_examined() {
    let lab = Lab::new();
    fs::write(lab.dir("alpha/.syncignore"), "/notes/sub/\n").unwrap();
    lab.init();
    lab.success("alpha", &["add", "notes/sub"]);
    fs::write(
        lab.dir("alpha/notes/sub/file.md"),
        "-----BEGIN PRIVATE KEY-----",
    )
    .unwrap();
    let report = coverage(&lab);
    assert_eq!(report["uninspected"]["directories"], 1);
    assert_eq!(report["unlisted"], 0);
    assert_eq!(report["selected"], 0);
}

#[test]
fn changed_scope_cannot_be_mistaken_for_a_first_revision_or_deletion() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["push"]);
    fs::write(lab.dir("alpha/.syncignore"), "*.md\n").unwrap();
    let report = coverage(&lab);
    assert_eq!(report["applied"], Value::Null);
    assert_eq!(report["first_revision_pending"], Value::Null);
    assert_eq!(report["deleted"], Value::Null);
    assert_eq!(
        report["warnings"],
        json!(["UNLISTED_FILES", "SCOPE_CHANGED"])
    );
    assert_eq!(report, scan(&lab)["coverage"]);
    assert!(!lab.run("alpha", &["diff"]).status.success());
}

#[test]
fn coverage_rejects_an_aliased_selected_file_before_reporting_or_reading_it() {
    let lab = Lab::new();
    lab.init();
    fs::hard_link(
        lab.dir("alpha/src/private.rs"),
        lab.dir("alpha/notes/alias.md"),
    )
    .unwrap();
    for args in [&["coverage", "--json"][..], &["clean", "preview", "--json"]] {
        let out = lab.run("alpha", args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("UNSAFE_PATH"));
    }
}

#[cfg(unix)]
#[test]
fn coverage_stops_at_symlinks_and_case_collisions() {
    let lab = Lab::new();
    lab.init();
    let alias = lab.dir("alpha/notes/alias");
    std::os::unix::fs::symlink(lab.dir("alpha/src"), &alias).unwrap();
    assert!(!lab.run("alpha", &["coverage"]).status.success());
    fs::remove_file(alias).unwrap();
    fs::write(lab.dir("alpha/notes/sub/FILE.md"), "collision").unwrap();
    assert!(!lab.run("alpha", &["coverage"]).status.success());
}

#[test]
fn truncated_task_groups_match_the_reviewed_findings() {
    let lab = Lab::new();
    lab.init();
    fs::write(
        lab.dir("alpha/notes/plan.md"),
        "- [x] 2026-01-02 done\n".repeat(120),
    )
    .unwrap();
    let report = scan(&lab);
    assert_eq!(report["truncated"], true);
    assert_eq!(report["findings"].as_array().unwrap().len(), 100);
    assert_eq!(report["completed_tasks"]["by_date"]["2026-01-02"], 100);
    fs::write(
        lab.dir("alpha/notes/plan.md"),
        "[unknown](unknown.md)\n".repeat(120),
    )
    .unwrap();
    let report = scan(&lab);
    assert_eq!(report["truncated"], true);
    assert_eq!(report["references"]["missing"], 100);
}

#[cfg(feature = "mcp")]
#[test]
fn age_identity_stops_mcp_scan_and_sync_without_disclosing_content() {
    let lab = Lab::new();
    lab.init();
    let marker = lab.dir("exchange/mergesync.json");
    let before = fs::read(&marker).unwrap();
    fs::write(
        lab.dir("alpha/notes/sub/file.md"),
        "AGE-SECRET-KEY-PQ-1SYNTHETIC",
    )
    .unwrap();
    let replies = super::mcp::rpc(
        &lab,
        "alpha",
        true,
        &[
            ("mergesync_status", json!({})),
            ("mergesync_coverage", json!({})),
            ("mergesync_clean_scan", json!({})),
            ("mergesync_sync", json!({})),
        ],
    );
    for reply in &replies[2..] {
        assert_eq!(reply["result"]["isError"], true);
        assert!(reply.to_string().contains("SENSITIVE_FILE"));
        assert!(!reply.to_string().contains("SYNTHETIC"));
    }
    assert_eq!(fs::read(marker).unwrap(), before);
    assert_eq!(
        fs::read(lab.dir("alpha/src/private.rs")).unwrap(),
        b"keep local"
    );
}

#[cfg(feature = "mcp")]
#[test]
fn cli_and_mcp_share_offline_coverage_and_never_accept_another_root() {
    let lab = Lab::new();
    lab.init();
    lab.success("alpha", &["push"]);
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    fs::rename(
        lab.dir("alpha/notes/sub/file.md"),
        lab.dir("alpha/notes/new.md"),
    )
    .unwrap();
    let replies = super::mcp::rpc(
        &lab,
        "alpha",
        false,
        &[
            ("mergesync_coverage", json!({})),
            ("mergesync_clean_scan", json!({})),
            ("mergesync_diff", json!({})),
            ("mergesync_coverage", json!({"root":"src"})),
        ],
    );
    let report = coverage(&lab);
    assert_eq!(
        report["warnings"],
        json!(["DELETION_REVIEW", "POSSIBLE_RENAME"])
    );
    assert_eq!(replies[2]["result"]["structuredContent"], report);
    assert_eq!(
        replies[3]["result"]["structuredContent"]["coverage"],
        report
    );
    assert_eq!(
        replies[4]["result"]["structuredContent"]["warning"],
        "DELETION_REVIEW"
    );
    assert_eq!(replies[5]["error"]["code"], -32602);
    assert!(!lab.dir("exchange").exists());
}

#[test]
fn coverage_reports_incomplete_setup_and_skipped_areas_without_enrolling_anything() {
    let lab = Lab::new();
    lab.success("alpha", &["init", "--id", "lab"]);
    assert_eq!(coverage(&lab)["selection"], "NEEDS_ROOTS");
    lab.success("alpha", &["add", "notes"]);
    let policy = lab.dir("alpha/.syncignore");
    fs::write(&policy, "# no rules\n").unwrap();
    let missing = coverage(&lab);
    assert_eq!(missing["selection"], "NEEDS_POLICY");
    assert_eq!(missing["applied"], Value::Null);
    assert_eq!(missing["first_revision_pending"], Value::Null);
    assert_eq!(missing["uninspected"]["directories"], 1);
    assert_eq!(fs::read_to_string(&policy).unwrap(), "# no rules\n");

    fs::write(&policy, "/notes/sub/\n!/notes/sub/file.md\n*.pem\n").unwrap();
    let notes = lab.dir("alpha/notes");
    fs::write(notes.join("token.pem"), "private").unwrap();
    fs::write(notes.join(".syncignore"), "*.md\n").unwrap();
    fs::write(notes.join("local.tmp"), "private").unwrap();
    fs::write(notes.join(".hidden.md"), "visible").unwrap();
    let report = coverage(&lab);
    assert_eq!(report["selected"], 1);
    assert_eq!(report["unlisted"], 0);
    assert_eq!(report["uninspected"]["directories"], 1);
    assert_eq!(report["uninspected"]["filtered"], 3);
    assert_eq!(report, scan(&lab)["coverage"]);
    lab.success("alpha", &["config", "upgrade", "include"]);
    let nested = coverage(&lab);
    assert_eq!(nested["selected"], 2);
    assert_eq!(nested["uninspected"]["filtered"], 2);
    assert_eq!(nested["review_only"], true);
    assert_eq!(nested["truncated"], false);
}

#[test]
fn clean_distinguishes_known_links_from_missing_and_unverifiable_targets() {
    let lab = Lab::new();
    fs::write(
        lab.dir("alpha/.syncignore"),
        "/notes/omitted-*.md\n/notes/sub/private/\n",
    )
    .unwrap();
    lab.init();
    let notes = lab.dir("alpha/notes");
    fs::create_dir(notes.join("sub/private")).unwrap();
    fs::write(notes.join("sub/private/hidden.md"), "sensitive").unwrap();
    fs::write(lab.dir("alpha/src/outside.md"), "external root").unwrap();
    let mut links = String::from("[selected](sub/file.md#heading) [missing](lost.md)\n");
    for i in 0..22 {
        fs::write(
            notes.join(format!("omitted-{i}.md")),
            "-----BEGIN PRIVATE KEY-----",
        )
        .unwrap();
        links.push_str(&format!("[outside](omitted-{i}.md)\n"));
    }
    links.push_str(
        "[a](../src/outside.md) [b](sub/private/hidden.md) [c](../../secret.md) [d](sub/FILE.md)\n",
    );
    links.push_str("[website](https://example.org/a.md)\n```\n[fenced](broken.md)\n```\n");
    fs::write(notes.join("links.md"), links).unwrap();
    let report = scan(&lab);
    assert_eq!(
        report["references"],
        json!({"selected":1,"outside_selection":22,"missing":1,"unverifiable":4})
    );
    assert_eq!(report["coverage"]["unlisted"], 22);
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(
        findings
            .iter()
            .filter(|v| v["kind"] == "reference_unresolved")
            .count(),
        1
    );
    assert_eq!(
        findings
            .iter()
            .filter(|v| v["kind"] == "reference_outside_selection")
            .count(),
        22
    );
    assert_eq!(
        findings
            .iter()
            .filter(|v| v["kind"] == "reference_unverifiable")
            .count(),
        4
    );
    for hidden in [
        "omitted-",
        "hidden.md",
        "secret.md",
        "outside.md",
        "lost.md",
        "PRIVATE",
    ] {
        assert!(!report.to_string().contains(hidden));
    }
}

#[test]
fn clean_dates_checked_tasks_and_locates_claims_without_excerpts_or_inferred_truth() {
    let lab = Lab::new();
    lab.init();
    let mut text =
        String::from("Current version is v0.3.0-dev.8.\nNo release and no VM rollout.\n");
    for i in 1..=8 {
        text.push_str(&format!("- [x] T{i} PRIVATE 2024-02-29\n"));
    }
    text.push_str("- [x] T9 undated\n- [X] T10 2025-02-29\n- [x] T11 2024-02-10 to 2024-03-10\n");
    text.push_str("- [ ] T12 2026-05-01\n```\nCurrent version is v1.2.3.\n```\n");
    fs::write(lab.dir("alpha/notes/plan.md"), text).unwrap();
    let report = scan(&lab);
    assert_eq!(
        report["completed_tasks"],
        json!({"by_date":{"2024-02-29":8},"undated":3})
    );
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 13);
    assert_eq!(findings[0]["kind"], "stale_version_candidate");
    assert_eq!(
        findings[0]["source"],
        json!({"path":"notes/plan.md","line":1})
    );
    assert_eq!(findings[1]["kind"], "stale_status_candidate");
    assert_eq!(findings[1]["source"]["line"], 2);
    assert_eq!(findings[2]["date"], "2024-02-29");
    assert_eq!(findings[10]["date"], Value::Null);
    assert!(!report.to_string().contains("PRIVATE"));
    assert!(!report.to_string().contains("dev.8"));
}

#[test]
fn closed_lists_distinguish_empty_r0_from_omissions_and_deletions_at_r1() {
    let lab = Lab::new();
    let note = lab.dir("alpha/notes/sub/file.md");
    fs::remove_file(&note).unwrap();
    let policy = "/notes/sub/*\n!/notes/sub/file.md\n";
    fs::write(lab.dir("alpha/.syncignore"), policy).unwrap();
    lab.init();

    let empty = scan(&lab);
    assert_eq!(empty["coverage"]["selection"], "READY");
    assert_eq!(empty["coverage"]["first_revision_pending"], true);
    assert_eq!(empty["coverage"]["selected"], 0);
    assert_eq!(empty["coverage"]["unlisted"], 0);

    let hidden = lab.dir("alpha/notes/sub/.new.md");
    fs::write(&hidden, "-----BEGIN PRIVATE KEY-----").unwrap();
    let first = scan(&lab);
    assert_eq!(first["coverage"]["applied"], 0);
    assert_eq!(first["coverage"]["unlisted"], 1);
    assert!(
        first["coverage"]["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!("UNLISTED_FILES"))
    );
    assert!(!first.to_string().contains(".new.md"));

    fs::write(&note, "published").unwrap();
    assert_eq!(scan(&lab)["coverage"]["added"], 1);
    lab.success("alpha", &["push"]);
    fs::write(lab.dir("alpha/notes/sub/another.md"), "omitted").unwrap();
    let status: Value = serde_json::from_str(&lab.success("alpha", &["status", "--json"])).unwrap();
    assert_eq!(status["remote"], "UP_TO_DATE");
    let current = scan(&lab);
    assert_eq!(current["coverage"]["applied"], 1);
    assert_eq!(current["coverage"]["first_revision_pending"], false);
    assert_eq!(current["coverage"]["unlisted"], 2);
    assert_eq!(current["coverage"]["added"], 0);
    assert_eq!(current["coverage"]["deleted"], 0);

    fs::rename(&note, lab.dir("alpha/notes/sub/moved.md")).unwrap();
    fs::rename(lab.dir("exchange"), lab.dir("offline")).unwrap();
    let review = scan(&lab);
    assert_eq!(review["coverage"]["deleted"], 1);
    assert_eq!(review["coverage"]["unlisted"], 3);
    let warnings = review["coverage"]["warnings"].as_array().unwrap();
    assert!(warnings.contains(&json!("DELETION_ONLY")));
    assert!(warnings.contains(&json!("POSSIBLE_RENAME")));
    let diff: Value = serde_json::from_str(&lab.success("alpha", &["diff", "--json"])).unwrap();
    assert_eq!(diff["deleted"], json!(["notes/sub/file.md"]));
    assert_eq!(diff["warning"], "DELETION_ONLY");
    assert!(!lab.dir("exchange").exists());
    assert_eq!(
        fs::read_to_string(lab.dir("alpha/.syncignore")).unwrap(),
        policy
    );
}

fn fixtures(lab: &Lab) {
    lab.init();
    for (name, data) in [
        ("copy.md", "client A"),
        ("blank.md", ""),
        ("ignored.tmp", "client A"),
        (
            "one.md",
            "---\nscope: product\nversion: 3\nrelease: FIRST_PRIVATE\n---\n[valid](sub/file.md) [missing](retired.md)\n[external](https://example.org/a.md)\n- [x] T17 completed\n",
        ),
        (
            "two.md",
            "---\nscope: product\nversion: 3\nrelease: SECOND_PRIVATE\n---\n- [ ] T17 active\n",
        ),
        (
            "older.md",
            "---\nscope: product\nversion: 2\nrelease: previous\n---\n",
        ),
    ] {
        fs::write(lab.dir("alpha/notes").join(name), data).unwrap();
    }
}

#[test]
fn report_is_local_deterministic_and_read_only() {
    let lab = Lab::new();
    fixtures(&lab);
    let before = lab.success("alpha", &["diff", "--json"]);
    let report = lab.success("alpha", &["clean", "scan", "--json"]);
    assert_eq!(report, lab.success("alpha", &["clean", "scan", "--json"]));
    let value: Value = serde_json::from_str(&report).unwrap();
    let list = value["findings"].as_array().unwrap();
    for code in [
        "duplicate",
        "empty",
        "reference_unresolved",
        "fact_conflict",
        "task_repeated",
        "task_completed",
    ] {
        assert_eq!(
            list.iter().filter(|v| v["kind"] == code).count(),
            1,
            "{report}"
        );
    }
    assert!(
        !report.contains("PRIVATE")
            && !report.contains("ignored.tmp")
            && !report.contains("private.rs")
    );
    let preview = lab.success("alpha", &["clean", "preview", "--json"]);
    assert!(preview.contains("review_only"));
    assert!(!lab.run("alpha", &["clean", "apply"]).status.success());
    assert_eq!(lab.success("alpha", &["diff", "--json"]), before);
    assert_eq!(
        fs::read(lab.dir("alpha/src/private.rs")).unwrap(),
        b"keep local"
    );
}

#[test]
fn malformed_or_unrelated_facts_do_not_create_conflicts() {
    let lab = Lab::new();
    lab.init();
    for (i, headers) in [
        "scope: lab\nidentity: a\nperiod: now",
        "scope: lab\nidentity: b\nperiod: now",
        "scope: lab\nidentity: a\nperiod: past",
        "scope: lab\nscope: lab",
        "scope: lab\n invalid: indentation",
        "scope: lab\ninvalid",
        "identity: a",
    ]
    .iter()
    .enumerate()
    {
        fs::write(
            lab.dir(&format!("alpha/notes/{i}.md")),
            format!("---\n{headers}\nfact: {i}\n---\n"),
        )
        .unwrap();
    }
    fs::write(lab.dir("alpha/notes/nontext.md"), [255, 254]).unwrap();
    let report: Value =
        serde_json::from_str(&lab.success("alpha", &["clean", "scan", "--json"])).unwrap();
    assert_eq!(report["skipped_markdown"], 1);
    assert_eq!(report["findings"], serde_json::json!([]));
}

#[test]
fn report_is_bounded_and_does_not_follow_links() {
    let lab = Lab::new();
    lab.init();
    let text = "[outside](../../private.md)\n[ok](sub/file.md)\n```\n[fake](bad.md)\n```\n";
    fs::write(lab.dir("alpha/notes/readme.md"), text).unwrap();
    let result = lab.success("alpha", &["clean", "scan", "--json"]);
    assert!(!result.contains("reference_unresolved"));
    for i in 0..120 {
        fs::write(lab.dir("alpha/notes").join(format!("{i}.md")), "").unwrap();
    }
    let report: Value =
        serde_json::from_str(&lab.success("alpha", &["clean", "preview", "--json"])).unwrap();
    assert_eq!(report["truncated"], true);
    assert!(report["findings"].as_array().unwrap().len() <= 100);
}
