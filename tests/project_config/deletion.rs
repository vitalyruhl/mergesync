//! Compare the complete product checkout, including the Git database and
//! index, against a hand-written expected delta. Never derive it from ms list.
use super::{Lab, warning};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn inventory(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut result = BTreeMap::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if path.is_dir() {
                result.insert(relative, vec![]);
                dirs.push(path);
            } else {
                result.insert(relative, fs::read(path).unwrap());
            }
        }
    }
    result
}

fn git(project: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("GIT_")
        {
            cmd.env_remove(name);
        }
    }
    let out = cmd
        .current_dir(project)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", project.join("empty-git-config"))
        .args(["-c", "core.excludesFile=empty-test-excludes"])
        .args([
            "-c",
            "core.autocrlf=false",
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn put(project: &Path, name: &str, data: &[u8]) {
    let path = project.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

const TRACKED: &str = ".Plan/tracked.md";
const STAGED: &str = ".Plan/staged.md";
const MEMORY: &str = ".serena/memories/deep/ü.md";
const IGNORED: &str = ".Plan/ignored.md";
const UNTRACKED: &str = ".Plan/untracked.md";

fn configured_pair() -> Lab {
    let lab = Lab::new();
    for dir in ["alpha", "beta"] {
        let project = lab.dir(dir);
        fs::create_dir_all(project.join(".Plan")).unwrap();
        fs::create_dir_all(project.join(".serena/memories")).unwrap();
        put(
            &project,
            ".syncignore",
            b"*.local\n/.Plan/Protected/\n!.Plan/Protected/reinclude.md\n",
        );
        put(
            &project,
            "filters.json",
            br#"{"excluded":{"suffixes":[".skip"]}}"#,
        );
        lab.success(dir, &["init", "--id", "matrix", "--rules", "filters.json"]);
        lab.success(dir, &["add", ".Plan", ".serena/memories"]);
    }
    let target = lab.dir("exchange");
    let remote = target.to_str().unwrap();
    lab.success(
        "alpha",
        &["remote", "add", "origin", remote, "--init", "--unsigned"],
    );
    lab.success("beta", &["remote", "add", "origin", remote]);
    for name in [TRACKED, STAGED, MEMORY, IGNORED, UNTRACKED] {
        put(&lab.dir("alpha"), name, b"original");
    }
    lab.success("alpha", &["push"]);
    lab.success("beta", &["pull"]);
    let b = lab.dir("beta");
    git(&b, &["init", "-q", "--template="]);
    put(&b, ".gitignore", b".Plan/ignored.md\n.Plan/hidden.local\n");
    for name in [
        ".Plan/Protected/reinclude.md",
        ".Plan/keep.local",
        ".Plan/hidden.local",
        ".Plan/target/output.md",
        ".Plan/cache.db",
        ".Plan/filter.skip",
        ".serena/private.md",
        ".serena/memories/deep/keep.local",
        ".Plan-other/tracked.md",
        "src/outside.md",
        "notes/sub/file.md",
    ] {
        put(&b, name, b"\x00unrelated\r\n\xff");
    }
    git(
        &b,
        &[
            "add",
            "--",
            TRACKED,
            STAGED,
            ".Plan/keep.local",
            "src/outside.md",
            ".gitignore",
            ".syncignore",
        ],
    );
    git(&b, &["commit", "-qm", "fixture"]);
    assert_eq!(git(&b, &["check-ignore", IGNORED]).trim(), IGNORED);
    assert_eq!(git(&b, &["ls-files", "--", TRACKED]).trim(), TRACKED);
    put(&b, ".Plan/keep.local", b"staged protected edit");
    git(&b, &["add", "--", ".Plan/keep.local"]);
    put(&b, ".Plan/keep.local", b"unstaged protected edit");
    lab
}

#[test]
fn normal_pull_deletes_only_selected_files_even_when_tracked_or_gitignored() {
    let lab = configured_pair();
    let b = lab.dir("beta");
    let mut expected = inventory(&b);
    for name in [TRACKED, IGNORED, MEMORY, UNTRACKED] {
        fs::remove_file(lab.dir("alpha").join(name)).unwrap();
        assert!(expected.remove(Path::new(name)).is_some());
    }
    lab.success("alpha", &["push"]);
    lab.success("beta", &["pull"]);
    assert_eq!(inventory(&b), expected);
    assert_eq!(
        git(&b, &["status", "--porcelain", "--", TRACKED]),
        " D .Plan/tracked.md\n"
    );
    assert_eq!(
        git(&b, &["show", ":.Plan/keep.local"]),
        "staged protected edit"
    );
}

fn forced_pull(republish: bool) {
    let lab = configured_pair();
    let b = lab.dir("beta");
    put(&b, STAGED, b"staged version");
    git(&b, &["add", "--", STAGED]);
    put(&b, STAGED, b"unstaged third version");
    put(&b, ".Plan/new-only-on-beta.md", b"new local");
    let mut expected = inventory(&b);
    let a = lab.dir("alpha");
    let source = inventory(&a);
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    assert_eq!(inventory(&a), source);
    if republish {
        for name in [STAGED, MEMORY, IGNORED, UNTRACKED] {
            fs::remove_file(a.join(name)).unwrap();
        }
        put(&a, TRACKED, b"replacement");
        lab.success("alpha", &["push"]);
    }
    let token = warning(&lab);
    for cmd in ["push", "pull", "sync"] {
        assert!(!lab.run("beta", &[cmd]).status.success());
        assert_eq!(inventory(&b), expected);
    }
    lab.success("beta", &["pull", "--force", "--expect", &token]);
    for name in [
        TRACKED,
        STAGED,
        MEMORY,
        IGNORED,
        UNTRACKED,
        ".Plan/new-only-on-beta.md",
    ] {
        assert!(expected.remove(Path::new(name)).is_some());
    }
    if republish {
        expected.insert(TRACKED.into(), b"replacement".to_vec());
    }
    assert_eq!(inventory(&b), expected);
    assert_eq!(git(&b, &["show", "HEAD:.Plan/staged.md"]), "original");
    assert_eq!(git(&b, &["show", ":.Plan/staged.md"]), "staged version");
    assert_eq!(
        git(&b, &["status", "--porcelain", "--", STAGED]),
        "MD .Plan/staged.md\n"
    );
    assert_eq!(
        git(&b, &["status", "--porcelain", "--", TRACKED]),
        if republish {
            " M .Plan/tracked.md\n"
        } else {
            " D .Plan/tracked.md\n"
        }
    );
}

#[test]
fn empty_force_pull_preserves_git_index_and_every_excluded_neighbor() {
    forced_pull(false)
}

#[test]
fn force_pull_of_republished_data_replaces_only_the_selected_worktree_bytes() {
    forced_pull(true)
}

#[test]
fn changed_policy_or_nested_repository_blocks_force_pull_before_any_deletion() {
    let lab = configured_pair();
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    let token = warning(&lab);
    let b = lab.dir("beta");
    let original = fs::read(b.join(".syncignore")).unwrap();
    for (path, bytes) in [
        (".syncignore", "*.tmp\n"),
        (".Plan/nested/.git", "gitdir: unrelated"),
        (".Plan/credentials.json", "dummy"),
    ] {
        put(&b, path, bytes.as_bytes());
        let before = inventory(&b);
        assert!(
            !lab.run("beta", &["pull", "--force", "--expect", &token])
                .status
                .success()
        );
        assert_eq!(inventory(&b), before);
        fs::remove_file(b.join(path)).unwrap();
        put(&b, ".syncignore", &original);
    }
}

#[test]
fn protected_directory_case_alias_cannot_receive_an_incoming_file() {
    let lab = configured_pair();
    let b = lab.dir("beta");
    lab.success("alpha", &["init", "--dangerous-reinit"]);
    put(&lab.dir("alpha"), ".Plan/protected/added.md", b"wrong case");
    put(&lab.dir("alpha"), ".Plan/aaa-first.md", b"must not arrive");
    fs::remove_file(lab.dir("alpha").join(TRACKED)).unwrap();
    lab.success("alpha", &["push"]);
    let token = warning(&lab);
    let before = inventory(&b);
    let out = lab.run("beta", &["pull", "--force", "--expect", &token]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("UNSAFE_PATH"));
    assert_eq!(inventory(&b), before);
    assert_eq!(warning(&lab), token);
}
