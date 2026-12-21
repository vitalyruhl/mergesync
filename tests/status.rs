use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::{TempDir, tempdir};

const RULES: &str = "/*
!/.serena/
/.serena/*
!/.serena/memories/
!/.Plan/
/.serena/memories/**
!/.serena/memories/**/
!/.serena/memories/**/*.md
/.Plan/**
!/.Plan/**/
!/.Plan/**/*.md
";

fn put(project: &Path, name: &str, data: &str) {
    let path = project.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn fixture() -> TempDir {
    let dir = tempdir().unwrap();
    put(dir.path(), ".syncignore", RULES);
    for name in [
        ".Plan/one.md",
        ".Plan/deep/Two.MD",
        ".Plan/README",
        ".serena/memories/.hidden/inner.md",
        ".serena/memories/cache.db",
        ".serena/memories/no_ext",
        ".serena/private.md",
        "src/untracked.rs",
    ] {
        put(dir.path(), name, "synthetic");
    }
    dir
}

fn cli(args: &[&str]) -> Output {
    let lab = fixture();
    Command::new(env!("CARGO_BIN_EXE_mergesync"))
        .current_dir(lab.path())
        .env("MERGESYNC_HOME", lab.path().join("isolated-home"))
        .args(args)
        .output()
        .unwrap()
}

fn run(dir: &Path, mode: &str, roots: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mergesync"));
    cmd.args(["status", mode, "--project"]).arg(dir);
    for root in roots {
        cmd.args(["--root", root]);
    }
    cmd.output().unwrap()
}

fn json(dir: &Path, roots: &[&str]) -> Value {
    let result = run(dir, "--json", roots);
    assert_eq!(result.status.code(), Some(0), "{:?}", result);
    assert!(result.stderr.is_empty());
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn welcome_is_successful_and_does_not_initialize_a_workspace() {
    let lab = tempfile::tempdir().unwrap();
    let bins = [
        env!("CARGO_BIN_EXE_mergesync"),
        #[cfg(feature = "short-alias")]
        env!("CARGO_BIN_EXE_ms"),
    ];
    for bin in bins {
        let out = Command::new(bin)
            .current_dir(lab.path())
            .env("MERGESYNC_HOME", lab.path().join("unused"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        let welcome = String::from_utf8(out.stdout).unwrap();
        for expected in [
            env!("CARGO_PKG_VERSION"),
            "mergesync init",
            "mergesync status",
            "mergesync --help",
        ] {
            assert!(welcome.contains(expected));
        }
        assert_eq!(fs::read_dir(lab.path()).unwrap().count(), 0);
    }
}

#[test]
fn cli_contract() {
    assert!(
        String::from_utf8(cli(&["--help"]).stdout)
            .unwrap()
            .contains("signed by default")
    );
    assert!(
        String::from_utf8(cli(&["--help"]).stdout)
            .unwrap()
            .contains("--project")
    );
    assert_eq!(
        cli(&["--version"]).stdout,
        format!("mergesync {}\n", env!("CARGO_PKG_VERSION")).as_bytes()
    );
    for args in [
        &["unknown"][..],
        &["push", "--unknown"],
        &["status", "--short"],
        &["push"],
        &["status", "--json", "--short", "--project", "."],
        &["status", "--project", ".", "--project", ".", "--json"],
        &["status", "--project", ".", "--bad"],
    ] {
        let out = cli(args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }
}

fn git(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join("empty-config"))
        .args([
            "-c",
            "core.ignoreCase=false",
            "-c",
            "core.excludesFile=empty-config",
        ])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn matches_git_for_each_candidate_and_prunes_excluded_parents() {
    let tmp = fixture();
    let dir = tmp.path();
    assert!(
        git(dir, &["init", "--quiet", "--template="])
            .status
            .success()
    );
    put(dir, ".Plan/.a/b/new.md", "new");
    put(dir, ".Plan/blocked/keep.md", "unreachable");
    for rules in [
        RULES.to_owned(),
        format!("{RULES}!/.Plan/README\n/.Plan/blocked/\n!/.Plan/blocked/keep.md\n# comment\n"),
        "*.*\n!/.Plan/\n!/.serena/\n/.serena/private.md\n".to_owned(),
        format!("{RULES}!/.Plan/deep/Tw?.[Mm][Dd]\n"),
    ] {
        put(dir, ".gitignore", &rules);
        put(dir, ".syncignore", &rules);
        let status = json(dir, &[".Plan", ".serena/memories"]);
        for name in [
            ".Plan/one.md",
            ".Plan/deep/Two.MD",
            ".Plan/README",
            ".Plan/.a/b/new.md",
            ".Plan/blocked/keep.md",
            ".serena/memories/.hidden/inner.md",
            ".serena/memories/cache.db",
            ".serena/memories/no_ext",
            ".serena/private.md",
            "src/untracked.rs",
        ] {
            let code = git(dir, &["check-ignore", "--no-index", "-q", "--", name])
                .status
                .code()
                .unwrap();
            assert!(matches!(code, 0 | 1));
            assert_eq!(
                status["files"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|file| file["path"] == name),
                code == 1,
                "{name} in {rules}"
            );
        }
    }
}

fn snapshot(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut items = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            items.extend(snapshot(&path));
        } else {
            items.push((
                path.clone(),
                fs::read(&path).unwrap(),
                fs::metadata(&path).unwrap().modified().unwrap(),
            ));
        }
    }
    items.sort();
    items
}

#[test]
fn stable_local_status_tracks_new_files_and_byte_edits_without_writes() {
    let tmp = fixture();
    let dir = tmp.path();
    assert!(
        git(dir, &["init", "--quiet", "--template="])
            .status
            .success()
    );
    put(dir, ".gitignore", ".Plan/\n.serena/\n");
    put(dir, ".git/refs/remotes/origin/main", &"1".repeat(40));
    let roots = [".serena/memories", ".Plan"];
    let before = snapshot(dir);
    let status = json(dir, &roots);
    assert_eq!(status["schema_version"], 1);
    assert_eq!(status["remote"], "UNCONFIGURED");
    assert_eq!(status["selection"], "READY");
    let files = status["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0]["path"], ".Plan/one.md");
    assert_eq!(files[1]["path"], ".serena/memories/.hidden/inner.md");
    for mode in ["--short", "--json"] {
        let a = run(dir, mode, &roots);
        let b = run(dir, mode, &[".Plan", ".serena/memories"]);
        assert!(a.status.success() && b.status.success());
        assert_eq!(a.stdout, b.stdout);
        let text = String::from_utf8(a.stdout).unwrap();
        assert!(text.contains("UNCONFIGURED") && !text.contains("synthetic"));
        if mode == "--short" {
            assert!(text.starts_with("UNCONFIGURED READY 2 files "));
        }
    }
    assert_eq!(before, snapshot(dir));
    let short = run(dir, "--short", &roots).stdout;
    put(dir, ".Plan/one.md", "different");
    let after = snapshot(dir);
    let edited = json(dir, &roots);
    assert_ne!(short, run(dir, "--short", &roots).stdout);
    assert_eq!(after, snapshot(dir));
    assert_ne!(edited["files"][0]["sha256"], files[0]["sha256"]);
    put(dir, ".serena/memories/a/b/fresh.md", "abc");
    let new = json(dir, &roots);
    assert_eq!(
        new["files"][2]["sha256"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(json(dir, &[".Plan"])["files"].as_array().unwrap().len(), 1);
    assert_eq!(
        new,
        json(
            dir,
            &[".Plan", ".Plan", ".serena/memories", ".serena/memories/a"]
        )
    );
}

#[test]
fn rejects_aliases_to_unapproved_files_and_policies() {
    let tmp = fixture();
    let dir = tmp.path();
    let link = dir.join(".Plan/alias.md");
    fs::hard_link(dir.join("src/untracked.rs"), &link).unwrap();
    refused(dir, ".Plan");
    fs::remove_file(link).unwrap();
    fs::hard_link(dir.join(".syncignore"), dir.join("policy-copy")).unwrap();
    refused(dir, ".Plan");
}

#[test]
fn age_identity_suffix_is_sensitive_even_with_unrecognized_content() {
    let tmp = fixture();
    put(tmp.path(), ".syncignore", "*.tmp\n");
    for name in ["identity.agekey", "BACKUP.AgeKey"] {
        let path = format!(".Plan/{name}");
        put(tmp.path(), &path, "opaque");
        let out = run(tmp.path(), "--json", &[".Plan"]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stderr, b"mergesync: SENSITIVE_FILE\n");
        assert!(out.stdout.is_empty());
        fs::remove_file(tmp.path().join(path)).unwrap();
    }
}

#[test]
fn age_identity_markers_split_across_reads_fail_closed() {
    let tmp = fixture();
    for marker in ["AGE-SECRET-KEY-1", "AGE-SECRET-KEY-PQ-1"] {
        let data = format!("{}{}SYNTHETIC", "a".repeat(16384 - 7), marker);
        put(tmp.path(), ".Plan/chunk.md", &data);
        let out = run(tmp.path(), "--json", &[".Plan"]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stderr, b"mergesync: SENSITIVE_FILE\n");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn rejects_key_markers_split_across_reads() {
    let tmp = fixture();
    let data = format!("{}-----BEGIN OPENSSH PRIVATE KEY-----", "a".repeat(16360));
    put(tmp.path(), ".Plan/chunk.md", &data);
    let out = run(tmp.path(), "--json", &[".Plan"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stderr, b"mergesync: SENSITIVE_FILE\n");
    assert!(out.stdout.is_empty());
}

#[test]
fn local_json_extends_the_defaults_only_when_requested() {
    let tmp = fixture();
    let dir = tmp.path();
    let local = tempdir().unwrap();
    let config = local.path().join("rules.json");
    let custom = || {
        Command::new(env!("CARGO_BIN_EXE_mergesync"))
            .args(["status", "--json", "--project"])
            .arg(dir)
            .args(["--root", ".Plan", "--rules"])
            .arg(&config)
            .output()
            .unwrap()
    };
    put(dir, ".syncignore", "*.tmp\n");
    put(dir, ".Plan/cache.DB", "db");
    put(dir, ".Plan/preview-week.md", "draft");
    put(dir, ".Plan/archive.save", "archive");
    let rules = r#"{
        "excluded":{"names":["README"],"prefixes":["Preview-"],"suffixes":[".SAVE"]},
        "sensitive":{"names":["restricted"],"prefixes":["secure-"],"suffixes":[".vault"]}
    }"#;
    put(dir, "config/selection.json", rules);
    assert_eq!(json(dir, &[".Plan"])["files"].as_array().unwrap().len(), 5);
    assert_eq!(custom().status.code(), Some(1));
    fs::write(&config, rules).unwrap();
    let result = custom();
    assert!(result.status.success(), "{result:?}");
    let status: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(status["files"].as_array().unwrap().len(), 2);
    for name in [
        "restricted",
        "SECURE-data",
        "test.vault",
        "id_rsa",
        ".env.local",
        "data.PFX",
    ] {
        let file = dir.join(".Plan").join(name);
        fs::write(&file, "fixture").unwrap();
        let out = custom();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stderr, b"mergesync: SENSITIVE_FILE\n");
        fs::remove_file(file).unwrap();
    }
    for invalid in [
        "{",
        r#"{"excluded":{"sufixes":[".temp"]}}"#,
        r#"{"sensitive":{"names":[""]}}"#,
    ] {
        fs::write(&config, invalid).unwrap();
        let out = custom();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stderr, b"mergesync: INVALID_POLICY\n");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn missing_or_blank_policy_never_selects_the_checkout() {
    let tmp = fixture();
    let dir = tmp.path();
    assert_eq!(json(dir, &[])["selection"], "NEEDS_ROOTS");
    fs::remove_file(dir.join(".syncignore")).unwrap();
    for policy in [None, Some("# empty\n\n")] {
        if let Some(text) = policy {
            put(dir, ".syncignore", text);
        }
        let status = json(dir, &[".Plan"]);
        assert_eq!(status["selection"], "NEEDS_POLICY");
        assert_eq!(status["files"], serde_json::json!([]));
    }
}

fn refused(dir: &Path, root: &str) {
    let result = run(dir, "--json", &[root]);
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert!(result.stdout.is_empty());
    assert!(!result.stderr.is_empty());
}

#[test]
fn rejects_escapes_keys_and_checkouts_even_under_permissive_rules() {
    let tmp = fixture();
    let dir = tmp.path();
    for root in [
        "",
        ".",
        "..",
        "../escape",
        "/absolute",
        r"C:\Windows",
        r"..\escape",
        ".git",
        ".Plan/../src",
        "con",
        "missing",
        ".Plan/one.md",
        "x:stream",
        ".plan",
    ] {
        refused(dir, root);
    }
    for rule in [
        "../escape",
        "!/.Plan/../outside",
        r"C:\x",
        "//server/share",
        "[oops",
    ] {
        put(dir, ".syncignore", rule);
        refused(dir, ".Plan");
    }
    put(dir, ".syncignore", "*.tmp\n");
    put(dir, ".Plan/target/output", "build");
    put(dir, ".Plan/cache.sqlite", "db");
    put(dir, ".Plan/ignored.tmp", "temp");
    assert_eq!(json(dir, &[".Plan"])["files"].as_array().unwrap().len(), 3);
    for name in [
        "id_rsa",
        "auth.key",
        ".env",
        "credentials.json",
        "key.pem",
        "id_ed25519",
        "note.md",
    ] {
        put(
            dir,
            &format!(".Plan/{name}"),
            if name == "note.md" {
                "-----BEGIN PRIVATE KEY-----"
            } else {
                "placeholder"
            },
        );
        refused(dir, ".Plan");
        fs::remove_file(dir.join(".Plan").join(name)).unwrap();
    }
    put(dir, ".Plan/inner/.git", "gitdir: elsewhere");
    refused(dir, ".Plan");
    refused(dir, ".Plan/inner");
}

#[test]
fn refuses_directory_links_at_or_below_the_approved_root() {
    let tmp = fixture();
    let outside = tempdir().unwrap();
    let dir = tmp.path();
    let link = dir.join(".Plan").join("link");
    #[cfg(windows)]
    assert!(
        Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .status()
            .unwrap()
            .success()
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    refused(dir, ".Plan");
    refused(dir, ".Plan/link");
}
