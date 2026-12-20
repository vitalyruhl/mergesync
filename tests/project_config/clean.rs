use super::*;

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
