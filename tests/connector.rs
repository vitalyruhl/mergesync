//! Disposable local CLI and provider fixtures only.
// The same source builds a standalone native fixture with no dependencies.
#[cfg(not(test))]
fn main() {
    use std::{
        fs,
        io::{BufRead, Read, Write},
    };
    let mut input = std::io::stdin().lock();
    let mut header = String::new();
    input.read_line(&mut header).unwrap();
    let request = header.trim_end();
    let mut log = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open("calls")
        .unwrap();
    writeln!(log, "{request}").unwrap();
    assert!(std::env::var_os("MERGESYNC_HOME").is_none());
    assert_eq!(std::env::args().count(), 1);
    let mode = fs::read_to_string("mode").unwrap_or_default();
    let pause = || {
        fs::write("waiting", b"").unwrap();
        while !std::path::Path::new("edited").exists() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let reply = |status: &str, extra: &str| {
        println!(r#"{{"request":{request},"status":"{status}"{extra}}}"#);
    };
    if request.contains(r#""hook":"describe""#) {
        if mode == "reader" {
            reply(
                "capabilities",
                r#","capabilities":["inventory","read","readback"]"#,
            );
        } else if mode == "incomplete" {
            reply("capabilities", r#","capabilities":["acquire"]"#);
        } else {
            reply(
                "capabilities",
                r#","capabilities":["acquire","release","inventory","read","write_new","readback","conditional_publish"]"#,
            );
        }
    } else if request.contains(r#""hook":"acquire""#) {
        match mode.as_str() {
            "timeout" | "timeout_cleanup" => std::thread::sleep(std::time::Duration::from_secs(30)),
            "waiting" => {
                pause();
                reply("ready", r#","handle":"use1""#);
            }
            "wrong_attempt" => {
                let (prefix, rest) = request.split_once(r#""attempt":"#).unwrap();
                let (_, suffix) = rest.split_once(',').unwrap();
                println!(
                    r#"{{"request":{prefix}"attempt":0,{suffix},"status":"ready","handle":"use1"}}"#
                );
            }
            "duplicate" => {
                reply("ready", r#","handle":"use1""#);
                reply("ready", r#","handle":"use1""#);
            }
            "oversized" => println!("{}", "z".repeat(1024 * 1024)),
            "stale" => println!(
                r#"{{"request":{},"status":"ready","handle":"use1"}}"#,
                request.replace("team", "other")
            ),
            "denied" | "cancelled" => reply(&mode, ""),
            "malformed" => println!("private error"),
            _ => reply("ready", r#","handle":"use1""#),
        }
    } else if request.contains(r#""hook":"release""#) {
        reply(
            if matches!(mode.as_str(), "cleanup" | "timeout_cleanup") {
                "cleanup_pending"
            } else {
                "released"
            },
            "",
        );
    } else if request.contains(r#""action":"inventory""#) {
        let mut names = fs::read_dir("archive")
            .unwrap()
            .map(|d| d.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        if mode == "path" {
            names.push("../untrusted.bundle".to_owned());
        }
        reply("completed", &format!(r#","objects":{names:?}"#));
    } else {
        let name = request
            .split_once(r#""name":""#)
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        assert!(name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.'));
        let path = std::path::Path::new("archive").join(name);
        if request.contains(r#""action":"write_new""#) {
            let mut payload = vec![];
            input.read_to_end(&mut payload).unwrap();
            assert!(payload.starts_with(b"age-encryption.org/v1\n"));
            if mode == "conflict" || path.exists() {
                reply("conflict", "");
            } else {
                if mode == "slow_bundle" && name.ends_with(".bundle") {
                    pause();
                }
                fs::write(&path, payload).unwrap();
                if mode == "slow_manifest" && name.ends_with(".json") {
                    pause();
                }
                if mode == "vanished_bundle" && name.ends_with(".json") {
                    for entry in fs::read_dir("archive").unwrap() {
                        let file = entry.unwrap();
                        if file.file_name().to_str().unwrap().ends_with(".bundle") {
                            fs::remove_file(file.path()).unwrap();
                        }
                    }
                }
                if mode != "lost" || !name.ends_with(".json") {
                    reply("completed", "");
                }
            }
        } else {
            let mut bytes = fs::read(&path).unwrap();
            if mode == "bad_bytes" && name.ends_with(".bundle") {
                *bytes.last_mut().unwrap() ^= 1;
            }
            reply("completed", "");
            std::io::stdout().write_all(&bytes).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use std::{
        fs,
        path::PathBuf,
        process::{Command, Output},
        sync::OnceLock,
    };
    use tempfile::TempDir;

    // Each test starts a newly compiled executable from a unique directory.
    // Allow cold Windows launches under load. A deliberately blocked worker
    // sleeps for 30 s, longer than the enforced request deadline.
    const WORKER_MS: &str = if cfg!(windows) { "12000" } else { "5000" };

    struct Lab(TempDir);

    impl Lab {
        fn new() -> Self {
            let lab = Self(tempfile::tempdir().unwrap());
            for dir in ["project/.git", "project/notes", "mirror", "tools"] {
                fs::create_dir_all(lab.path(dir)).unwrap();
            }
            fs::write(lab.path("project/.syncignore"), b"*.tmp\n").unwrap();
            fs::write(lab.path("project/notes/a.md"), b"local only").unwrap();
            lab.ok(&["init", "--id", "sample", "--root", "notes"]);
            lab
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn run(&self, args: &[&str]) -> Output {
            Command::new(env!("CARGO_BIN_EXE_mergesync"))
                .current_dir(self.path("project"))
                .env("MERGESYNC_HOME", self.path("profiles"))
                .args(args)
                .output()
                .unwrap()
        }

        fn ok(&self, args: &[&str]) -> String {
            let out = self.run(args);
            assert!(out.status.success(), "{args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap()
        }

        fn status(&self) -> Value {
            serde_json::from_str(&self.ok(&["connector", "status", "--json"])).unwrap()
        }

        fn tool(&self) -> PathBuf {
            static WORKER: OnceLock<Vec<u8>> = OnceLock::new();
            let bytes = WORKER.get_or_init(|| {
                let temp = tempfile::tempdir().unwrap();
                let exe = temp.path().join("test-provider.exe");
                let built = Command::new("rustc")
                    .arg("--edition=2024")
                    .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/connector.rs"))
                    .arg("-o")
                    .arg(&exe)
                    .output()
                    .unwrap();
                assert!(built.status.success(), "{built:?}");
                fs::read(exe).unwrap()
            });
            let path = self.path("tools/worker.exe");
            fs::write(&path, bytes).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            }
            path
        }

        fn wait_profile(&self, ms: &str) {
            self.ok(&[
                "remote",
                "add",
                "origin",
                self.path("mirror").to_str().unwrap(),
                "--init",
                "--unsigned",
            ]);
            self.ok(&[
                "connector",
                "set",
                "team",
                self.tool().to_str().unwrap(),
                "none",
                ms,
            ]);
        }

        fn calls(&self) -> Vec<Value> {
            fs::read_to_string(self.path("tools/calls"))
                .unwrap_or_default()
                .lines()
                .map(|s| serde_json::from_str(s).unwrap())
                .collect()
        }

        fn mode(&self, value: &str) {
            fs::write(self.path("tools/mode"), value).unwrap();
        }

        fn transport(&self, wait: bool) {
            let recipient: Value =
                serde_json::from_str(&self.ok(&["encryption", "keygen", "--json"])).unwrap();
            fs::write(
                self.path("recipients.txt"),
                recipient["recipient"].as_str().unwrap(),
            )
            .unwrap();
            self.ok(&["encryption", "configure", "../recipients.txt"]);
            self.ok(&[
                "remote",
                "add",
                "origin",
                self.path("mirror").to_str().unwrap(),
                "--init",
            ]);
            fs::create_dir(self.path("tools/archive")).unwrap();
            fs::copy(
                self.path("mirror/mergesync.json"),
                self.path("tools/archive/mergesync.json"),
            )
            .unwrap();
            let tool = self.tool();
            let tool = tool.to_str().unwrap();
            self.ok(&[
                "connector",
                "set",
                "team",
                if wait { tool } else { "direct" },
                tool,
                WORKER_MS,
            ]);
        }

        fn state(&self) -> PathBuf {
            fs::read_dir(self.path("profiles"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path()
                .join("state")
        }

        fn journal(&self) -> Value {
            serde_json::from_slice(&fs::read(self.state().join("journal.json")).unwrap()).unwrap()
        }

        fn pending(&self) -> usize {
            self.journal()["pending"].as_array().unwrap().len()
        }

        fn edit_during_sync(&self, mode: &str, edit: impl FnOnce()) -> Output {
            self.mode(mode);
            let result = std::thread::scope(|scope| {
                let task = scope.spawn(|| self.run(&["connector", "run", "sync", "--json"]));
                let start = std::time::Instant::now();
                while !self.path("tools/waiting").is_file() {
                    assert!(!task.is_finished() && start.elapsed().as_secs() < 45);
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                edit();
                fs::write(self.path("tools/edited"), b"").unwrap();
                task.join().unwrap()
            });
            self.mode("");
            result
        }
    }

    #[test]
    fn configuring_readiness_is_local_and_never_implicitly_runs_the_tool() {
        let lab = Lab::new();
        assert_eq!(lab.status()["configured"], false);
        lab.wait_profile(WORKER_MS);
        let status = lab.status();
        assert_eq!(status["connection"], "wait_for_ready");
        assert!(!status.to_string().contains("worker.exe"));
        assert!(!lab.run(&["sync"]).status.success());
        assert!(lab.calls().is_empty());
        assert_eq!(fs::read_dir(lab.path("mirror")).unwrap().count(), 1);
        lab.ok(&["connector", "remove"]);
        assert_eq!(lab.status()["configured"], false);
    }

    #[test]
    fn connector_blocks_forced_init_and_legacy_explicit_storage_access() {
        let lab = Lab::new();
        lab.wait_profile(WORKER_MS);
        let forced = lab.run(&["init", "--force"]);
        let explicit = |project: &str| {
            lab.run(&[
                "sync",
                "--project",
                project,
                "--root",
                "notes",
                "--state",
                lab.state().to_str().unwrap(),
                "--target",
                lab.path("mirror").to_str().unwrap(),
                "--id",
                "sample",
            ])
        };
        let project = lab.path("project");
        let project = project.to_str().unwrap();
        for out in [
            forced,
            explicit(project),
            explicit(&format!("{project}{}", std::path::MAIN_SEPARATOR)),
        ] {
            assert!(!out.status.success(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("CONNECTOR_REQUIRED"),
                "{out:?}"
            );
        }
        assert!(lab.calls().is_empty());
        assert_eq!(lab.status()["configured"], true);
        assert!(!lab.state().join("journal.json").exists());
        assert_eq!(fs::read_dir(lab.path("mirror")).unwrap().count(), 1);
    }

    #[test]
    fn refuse_unsafe_executables_and_plaintext_delegation() {
        let lab = Lab::new();
        let mirror = lab.path("mirror");
        lab.ok(&[
            "remote",
            "add",
            "origin",
            mirror.to_str().unwrap(),
            "--init",
            "--unsigned",
        ]);
        let exe = lab.tool();
        for bad in [
            "project/worker.exe",
            "mirror/worker.exe",
            "tools/worker.cmd",
        ] {
            let exe = lab.path(bad);
            fs::copy(lab.path("tools/worker.exe"), &exe).unwrap();
            assert!(
                !lab.run(&[
                    "connector",
                    "set",
                    "team",
                    exe.to_str().unwrap(),
                    "none",
                    "1000"
                ])
                .status
                .success()
            );
        }
        let exe = exe.to_str().unwrap();
        for args in [
            ["team", "direct", exe, "1000"],
            ["../bad", exe, "none", "1000"],
            ["team", exe, "none", "0"],
            ["team", exe, "none", "120001"],
            ["team", "worker.exe", "none", "1000"],
        ] {
            assert!(
                !lab.run(&[&["connector", "set"][..], &args].concat())
                    .status
                    .success()
            );
        }
        assert_eq!(lab.status()["configured"], false);
    }

    #[test]
    fn session_negotiates_and_returns_only_its_usage_handle() {
        let lab = Lab::new();
        lab.wait_profile(WORKER_MS);
        lab.ok(&["connector", "run", "sync"]);
        let calls = lab.calls();
        assert_eq!(
            calls
                .iter()
                .map(|x| x["hook"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["describe", "acquire", "release"]
        );
        assert!(
            calls
                .iter()
                .all(|c| c["job"] == calls[0]["job"] && c["target"] == "team")
        );
        assert_ne!(calls[1]["attempt"], calls[2]["attempt"]);
        assert_eq!(calls[2]["handle"], "use1");
        assert_eq!(fs::read_dir(lab.path("mirror")).unwrap().count(), 3);
        // Windows can still have the former executable mapped after exit.
        // Replace the path as an updater would, without truncating that image.
        let worker = lab.path("tools/worker.exe");
        fs::rename(&worker, lab.path("tools/previous.exe")).unwrap();
        fs::write(&worker, b"changed").unwrap();
        assert!(!lab.run(&["connector", "run", "status"]).status.success());
        assert_eq!(lab.calls(), calls);
    }

    #[test]
    fn only_matching_bounded_readiness_permits_file_access() {
        let lab = Lab::new();
        lab.wait_profile(WORKER_MS);
        fs::rename(lab.path("mirror"), lab.path("offline")).unwrap();
        for mode in [
            "incomplete",
            "denied",
            "cancelled",
            "stale",
            "wrong_attempt",
            "duplicate",
            "malformed",
            "oversized",
            "timeout",
        ] {
            lab.mode(mode);
            let start = std::time::Instant::now();
            let result = lab.run(&["connector", "run", "status", "--json"]);
            assert!(!result.status.success(), "{mode}");
            assert!(start.elapsed().as_secs() < 26);
            let err = String::from_utf8_lossy(&result.stderr);
            assert!(
                err.contains("CONNECTOR") && !err.contains("private error"),
                "{err}"
            );
            let calls = lab.calls();
            assert_eq!(
                calls.last().expect("expected provider invocation")["hook"],
                if mode == "incomplete" {
                    "describe"
                } else {
                    "release"
                },
                "{mode}: {result:?}"
            );
            if mode == "timeout" {
                assert!(err.contains("CONNECTOR_TIMEOUT"), "{err}");
                assert_eq!(calls[calls.len() - 2]["job"], calls.last().unwrap()["job"]);
                assert!(calls.last().unwrap().get("handle").is_none());
            }
            assert!(!lab.path("mirror").exists());
        }
    }

    #[test]
    fn interrupted_acquire_preserves_an_unconfirmed_release_until_reconciliation() {
        let lab = Lab::new();
        lab.wait_profile(WORKER_MS);
        lab.mode("timeout_cleanup");
        let result = lab.run(&["connector", "run", "sync", "--json"]);
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("CONNECTOR_TIMEOUT"),
            "{result:?}"
        );
        assert_eq!(lab.pending(), 1);
        assert_eq!(lab.status()["cleanup_pending"], true);
        let first = lab.calls();
        assert_eq!(first[2]["hook"], "release");
        assert!(first[2].get("handle").is_none());
        lab.mode("");
        lab.ok(&["connector", "run", "status"]);
        let calls = lab.calls();
        assert_eq!(calls[3]["hook"], "release");
        assert_eq!(first[2]["job"], calls[3]["job"]);
        assert_ne!(first[2]["attempt"], calls[3]["attempt"]);
        assert_eq!(lab.status()["cleanup_pending"], false);
        assert_eq!(lab.pending(), 1);
        assert_eq!(fs::read_dir(lab.path("mirror")).unwrap().count(), 1);
    }

    #[test]
    fn late_readiness_cannot_publish_edits_made_while_waiting() {
        let lab = Lab::new();
        lab.wait_profile(WORKER_MS);
        let result = lab.edit_during_sync("waiting", || {
            let other = lab.run(&["connector", "run", "status", "--json"]);
            assert!(
                String::from_utf8_lossy(&other.stderr).contains("CONNECTOR_BUSY"),
                "{other:?}"
            );
            fs::write(lab.path("project/notes/a.md"), b"new edit").unwrap();
        });
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("SOURCE_CHANGED"),
            "{result:?}"
        );
        assert_eq!(lab.calls().last().unwrap()["hook"], "release");
        assert_eq!(
            fs::read(lab.path("project/notes/a.md")).unwrap(),
            b"new edit"
        );
        assert_eq!(lab.pending(), 1);
        assert_eq!(fs::read_dir(lab.path("mirror")).unwrap().count(), 1);
    }

    #[test]
    fn late_bundle_reply_requires_the_original_files_selection_and_binding() {
        for (name, data, error) in [
            ("project/notes/a.md", b"edited".as_slice(), "SOURCE_CHANGED"),
            (
                "project/.syncignore",
                b"*.tmp\n# same files, different policy\n",
                "SOURCE_CHANGED",
            ),
            ("config.json", b"", "PROFILE_CHANGED"),
        ] {
            let lab = Lab::new();
            lab.transport(true);
            let result = lab.edit_during_sync("slow_bundle", || {
                if name == "config.json" {
                    let config = lab.state().with_file_name(name);
                    let mut changed: Value =
                        serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
                    changed["format"] = "json".into();
                    fs::write(config, serde_json::to_vec(&changed).unwrap()).unwrap();
                } else {
                    fs::write(lab.path(name), data).unwrap();
                }
            });
            assert!(
                String::from_utf8_lossy(&result.stderr).contains(error),
                "{name} {result:?}"
            );
            assert_eq!(lab.pending(), 1);
            assert!(!lab.path("tools/archive/0000000000000001.json").exists());
            assert!(
                !lab.calls()
                    .iter()
                    .any(|r| r["action"] == "write_new" && r["name"] == "0000000000000001.json")
            );
            assert_eq!(lab.calls().last().unwrap()["hook"], "release");
        }
    }

    #[test]
    fn late_manifest_reply_leaves_new_bytes_and_reconciles_the_original_capture() {
        let lab = Lab::new();
        lab.transport(true);
        let file = lab.path("project/notes/a.md");
        let result =
            lab.edit_during_sync("slow_manifest", || fs::write(&file, b"newer B").unwrap());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains("SOURCE_CHANGED"),
            "{result:?}"
        );
        assert_eq!(fs::read(&file).unwrap(), b"newer B");
        assert_eq!(lab.pending(), 1);
        assert_eq!(lab.journal()["applied"], 0);
        let committed = lab.path("tools/archive/0000000000000001.json");
        let bytes = fs::read(&committed).unwrap();
        let report: Value =
            serde_json::from_str(&lab.ok(&["connector", "run", "sync", "--json"])).unwrap();
        assert_eq!(report["revision"], 2);
        assert_eq!(lab.pending(), 0);
        assert_eq!(fs::read(&file).unwrap(), b"newer B");
        assert_eq!(fs::read(&committed).unwrap(), bytes);
        assert_eq!(
            lab.calls()
                .iter()
                .filter(|r| r["action"] == "write_new")
                .count(),
            4
        );
    }

    #[test]
    fn outstanding_release_precedes_selection_and_key_checks() {
        for encrypted in [false, true] {
            let lab = Lab::new();
            if encrypted {
                lab.transport(true);
            } else {
                lab.wait_profile(WORKER_MS);
            }
            lab.mode("cleanup");
            let status = ["connector", "run", "status"];
            assert!(!lab.run(&status).status.success());
            assert_eq!(lab.status()["cleanup_pending"], true);
            let previous = lab.calls().pop().unwrap();
            let input = if encrypted {
                lab.state().with_file_name("encryption")
            } else {
                lab.path("project/.syncignore")
            };
            fs::rename(&input, lab.path("unavailable")).unwrap();
            lab.mode("");
            assert!(!lab.run(&status).status.success());
            assert_eq!(lab.status()["cleanup_pending"], false);
            let release = lab.calls().pop().unwrap();
            assert_eq!(release["hook"], "release");
            assert_eq!(release["job"], previous["job"]);
            assert_ne!(release["attempt"], previous["attempt"]);
        }
    }

    #[test]
    fn resume_apply_checks_the_ready_file_target_before_touching_working_files() {
        let lab = Lab::new();
        lab.wait_profile(WORKER_MS);
        let sync = ["connector", "run", "sync"];
        lab.mode("denied");
        assert!(!lab.run(&sync).status.success());
        let mut interrupted = lab.journal();
        lab.mode("");
        lab.ok(&sync);
        let done = lab.journal();
        // Model a fresh reader interrupted after importing r1 but before apply.
        interrupted["pending"] = serde_json::json!([]);
        interrupted["applying"] = serde_json::json!({
            "commit":done["base"], "revision":1, "receipt":done["receipt"]
        });
        fs::write(
            lab.state().join("journal.json"),
            serde_json::to_vec(&interrupted).unwrap(),
        )
        .unwrap();
        let file = lab.path("project/notes/a.md");
        fs::remove_file(&file).unwrap();
        fs::rename(lab.path("mirror"), lab.path("unavailable")).unwrap();
        let unavailable = lab.run(&sync);
        assert!(!unavailable.status.success(), "{unavailable:?}");
        assert!(!file.exists());
        assert_eq!(lab.journal(), interrupted);
        fs::rename(lab.path("unavailable"), lab.path("mirror")).unwrap();
        lab.ok(&sync);
        assert_eq!(fs::read(file).unwrap(), b"local only");
        assert_eq!(lab.journal()["applying"], Value::Null);
    }

    #[test]
    fn reader_negotiates_only_retrieval_and_rejects_non_object_paths() {
        let lab = Lab::new();
        lab.transport(false);
        lab.mode("reader");
        lab.ok(&["connector", "run", "status"]);
        let out = lab.run(&["connector", "run", "sync", "--json"]);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("CONNECTOR_UNSUPPORTED"),
            "{out:?}"
        );
        lab.mode("path");
        let out = lab.run(&["connector", "run", "status", "--json"]);
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("CONNECTOR_INVALID_INVENTORY"),
            "{out:?}"
        );
        assert_eq!(lab.calls().last().unwrap()["action"], "inventory");
        assert_eq!(fs::read_dir(lab.path("mirror")).unwrap().count(), 1);
    }

    #[test]
    fn lost_release_is_reported_and_reconciled_without_repeating_the_sync() {
        let lab = Lab::new();
        lab.wait_profile(WORKER_MS);
        lab.mode("cleanup");
        assert!(!lab.run(&["connector", "run", "sync"]).status.success());
        assert_eq!(lab.status()["cleanup_pending"], true);
        assert!(!lab.run(&["connector", "remove"]).status.success());
        lab.mode("");
        lab.ok(&["connector", "run", "status"]);
        let releases = lab
            .calls()
            .into_iter()
            .filter(|x| x["hook"] == "release")
            .collect::<Vec<_>>();
        assert_eq!(releases.len(), 3);
        assert_eq!(releases[0]["job"], releases[1]["job"]);
        assert_ne!(releases[0]["job"], releases[2]["job"]);
        assert_eq!(lab.status()["cleanup_pending"], false);
        assert_eq!(fs::read_dir(lab.path("mirror")).unwrap().count(), 3);
    }

    #[test]
    fn denial_queues_distinct_snapshots_once_and_sync_publishes_in_order() {
        let lab = Lab::new();
        lab.wait_profile(WORKER_MS);
        lab.mode("denied");
        for _ in 0..2 {
            assert!(!lab.run(&["connector", "run", "sync"]).status.success());
            assert_eq!(lab.pending(), 1);
        }
        fs::write(lab.path("project/notes/a.md"), "newer").unwrap();
        assert!(!lab.run(&["connector", "run", "sync"]).status.success());
        assert_eq!(lab.pending(), 2);
        assert!(!lab.run(&["connector", "remove"]).status.success());
        lab.mode("");
        lab.ok(&["connector", "run", "sync"]);
        assert_eq!(lab.pending(), 0);
        assert!(lab.path("mirror/0000000000000002.json").is_file());
        lab.ok(&["connector", "remove"]);
        let history: Value = serde_json::from_str(&lab.ok(&["history", "--json"])).unwrap();
        assert_eq!(history.as_array().unwrap().len(), 2);
        assert_eq!(fs::read(lab.path("project/notes/a.md")).unwrap(), b"newer");
    }
    #[test]
    fn backup_disallows_downstream_operations_without_invoking_a_worker() {
        let lab = Lab::new();
        lab.ok(&[
            "remote",
            "add",
            "origin",
            lab.path("mirror").to_str().unwrap(),
            "--init",
            "--unsigned",
        ]);
        lab.ok(&[
            "connector",
            "set",
            "team",
            lab.tool().to_str().unwrap(),
            "none",
            WORKER_MS,
            "backup",
        ]);
        assert_eq!(lab.status()["purpose"], "backup");
        for action in ["restore", "pull", "resolve"] {
            assert!(!lab.run(&["connector", "run", action]).status.success());
        }
        assert!(lab.calls().is_empty());
        lab.ok(&["connector", "run", "status"]);
        assert!(lab.calls().iter().all(|c| c["purpose"] == "backup"));
    }

    #[test]
    fn backup_refuses_peer_head_without_publishing_or_applying() {
        let owner = Lab::new();
        let mirror = owner.path("mirror");
        owner.ok(&[
            "remote",
            "add",
            "origin",
            mirror.to_str().unwrap(),
            "--init",
            "--unsigned",
        ]);
        owner.ok(&["sync"]);
        owner.ok(&[
            "connector",
            "set",
            "team",
            owner.tool().to_str().unwrap(),
            "none",
            WORKER_MS,
            "backup",
        ]);
        let peer = Lab::new();
        fs::remove_file(peer.path("project/notes/a.md")).unwrap();
        peer.ok(&["remote", "add", "origin", mirror.to_str().unwrap()]);
        peer.ok(&["restore"]);
        fs::write(peer.path("project/notes/a.md"), b"peer-only change").unwrap();
        peer.ok(&["sync"]);
        let remote = fs::read(mirror.join("0000000000000002.json")).unwrap();
        let out = owner.run(&["connector", "run", "sync", "--json"]);
        assert!(!out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("BACKUP_TARGET_ADVANCED"),
            "{out:?}"
        );
        assert_eq!(
            fs::read(owner.path("project/notes/a.md")).unwrap(),
            b"local only"
        );
        assert_eq!(
            fs::read(mirror.join("0000000000000002.json")).unwrap(),
            remote
        );
        assert!(!mirror.join("0000000000000003.json").exists());
        assert_eq!(owner.calls().last().unwrap()["hook"], "release");
    }

    #[test]
    fn connector_signing_status_verifies_the_provider_before_reporting_a_checkpoint() {
        let lab = Lab::new();
        lab.transport(true);
        assert!(!lab.run(&["signing", "status"]).status.success());
        assert!(lab.calls().is_empty());
        let request = ["connector", "run", "signing-status", "--json"];
        let first: Value = serde_json::from_str(&lab.ok(&request)).unwrap();
        assert_eq!(first["mode"], "SIGNED_ENCRYPTED");
        assert_eq!(first["revision"], 0);
        assert!(first["archive"].is_string());
        assert!(first["public_key"].is_string());
        assert_eq!(lab.calls().last().unwrap()["hook"], "release");
        lab.ok(&["connector", "run", "sync"]);
        let next: Value = serde_json::from_str(&lab.ok(&request)).unwrap();
        assert_eq!(next["revision"], 1);
        assert_eq!(next["archive"], first["archive"]);
        assert_ne!(next["head"], first["head"]);
        assert_eq!(next["head"], lab.journal()["receipt"]);
        fs::write(lab.path("tools/archive/0000000000000001.json"), "invalid").unwrap();
        let result = lab.run(&request);
        assert!(!result.status.success());
        assert!(!String::from_utf8_lossy(&result.stdout).contains(next["head"].as_str().unwrap()));
        assert_eq!(lab.calls().last().unwrap()["hook"], "release");
    }

    fn shared_pair() -> (Lab, Lab) {
        let a = Lab::new();
        let b = Lab::new();
        fs::remove_file(b.path("project/notes/a.md")).unwrap();
        let member = |lab: &Lab| {
            let key: Value =
                serde_json::from_str(&lab.ok(&["encryption", "keygen", "--json"])).unwrap();
            key["recipient"].as_str().unwrap().to_owned()
        };
        let group = format!("{}\n{}\n", member(&a), member(&b));
        for lab in [&a, &b] {
            fs::write(lab.path("group.txt"), &group).unwrap();
        }
        let policy: Value =
            serde_json::from_str(&a.ok(&["encryption", "configure", "../group.txt", "--json"]))
                .unwrap();
        b.ok(&[
            "encryption",
            "configure",
            "../group.txt",
            policy["group"].as_str().unwrap(),
        ]);
        a.ok(&[
            "remote",
            "add",
            "origin",
            a.path("mirror").to_str().unwrap(),
            "--init",
        ]);
        let signing = |lab: &Lab| {
            serde_json::from_str::<Value>(&lab.ok(&["signing", "status", "--json"])).unwrap()
        };
        let source = signing(&a);
        b.ok(&[
            "signing",
            "join",
            source["archive"].as_str().unwrap(),
            "0",
            source["head"].as_str().unwrap(),
            source["public_key"].as_str().unwrap(),
        ]);
        fs::create_dir(a.path("tools/archive")).unwrap();
        for path in [a.path("tools/archive"), b.path("mirror")] {
            fs::copy(a.path("mirror/mergesync.json"), path.join("mergesync.json")).unwrap();
        }
        b.ok(&[
            "remote",
            "add",
            "origin",
            b.path("mirror").to_str().unwrap(),
        ]);
        a.ok(&[
            "signing",
            "trust",
            signing(&b)["public_key"].as_str().unwrap(),
        ]);
        let exe = a.tool();
        let provider = exe.to_str().unwrap();
        for lab in [&a, &b] {
            lab.ok(&["connector", "set", "team", provider, provider, WORKER_MS]);
        }
        a.ok(&["connector", "run", "sync"]);
        b.ok(&["connector", "run", "restore"]);
        (a, b)
    }

    #[test]
    fn shared_provider_merges_offline_edits_and_requires_conflict_review() {
        let (a, b) = shared_pair();
        let sync = ["connector", "run", "sync"];
        let pull = ["connector", "run", "pull"];
        fs::write(a.path("project/notes/independent.md"), b"queued").unwrap();
        a.mode("denied");
        assert!(!a.run(&sync).status.success());
        assert_eq!(a.pending(), 1);
        a.mode("");
        fs::write(b.path("project/notes/a.md"), b"other writer\n").unwrap();
        b.ok(&sync);
        a.ok(&sync);
        b.ok(&pull);
        for lab in [&a, &b] {
            assert_eq!(
                fs::read(lab.path("project/notes/independent.md")).unwrap(),
                b"queued"
            );
            assert_eq!(
                fs::read(lab.path("project/notes/a.md")).unwrap(),
                b"other writer\n"
            );
            assert_eq!(lab.pending(), 0);
        }
        let path = "project/notes/a.md";
        fs::write(a.path(path), b"first\n").unwrap();
        fs::write(b.path(path), b"second\n").unwrap();
        a.ok(&sync);
        let conflict = b.run(&sync);
        assert!(
            String::from_utf8_lossy(&conflict.stderr).contains("CONFLICT"),
            "{conflict:?}"
        );
        assert_eq!(fs::read(a.path(path)).unwrap(), b"first\n");
        assert_eq!(fs::read(b.path(path)).unwrap(), b"second\n");
        let state: Value =
            serde_json::from_str(&b.ok(&["connector", "run", "status", "--json"])).unwrap();
        assert_eq!(state["revision"], 4);
        let reviewed = state["conflict"].as_str().unwrap();
        assert!(
            !b.run(&["connector", "run", "resolve", "--reviewed", "wrong"])
                .status
                .success()
        );
        assert!(!a.path("tools/archive/0000000000000005.json").exists());
        fs::write(b.path(path), b"first and second\n").unwrap();
        b.ok(&["connector", "run", "resolve", "--reviewed", reviewed]);
        a.ok(&pull);
        for lab in [&a, &b] {
            assert_eq!(fs::read(lab.path(path)).unwrap(), b"first and second\n");
            assert_eq!(lab.pending(), 0);
            assert_eq!(
                fs::read(lab.path("mirror/0000000000000005.json")).unwrap(),
                fs::read(a.path("tools/archive/0000000000000005.json")).unwrap()
            );
        }
    }

    #[test]
    fn lost_resolve_acknowledgement_reuses_only_the_approved_snapshot() {
        let (a, b) = shared_pair();
        let sync = ["connector", "run", "sync"];
        let file = "project/notes/a.md";
        fs::write(a.path(file), b"remote\n").unwrap();
        fs::write(b.path(file), b"local\n").unwrap();
        a.ok(&sync);
        assert!(!b.run(&sync).status.success());
        let conflict = b.journal();
        let reviewed = conflict["conflict"].as_str().unwrap();
        let resolve = ["connector", "run", "resolve", "--reviewed", reviewed];
        fs::write(b.path(file), b"approved\n").unwrap();
        a.mode("lost");
        assert!(!b.run(&resolve).status.success());
        assert!(a.path("tools/archive/0000000000000003.json").is_file());
        let approved = b.journal();
        assert_eq!(approved["pending"][0]["reviewed"], reviewed);
        a.mode("");
        fs::write(b.path(file), b"new edit\n").unwrap();
        let changed = b.run(&resolve);
        assert!(
            String::from_utf8_lossy(&changed.stderr).contains("SOURCE_CHANGED"),
            "{changed:?}"
        );
        assert_eq!(b.journal(), approved);
        assert_eq!(fs::read(b.path(file)).unwrap(), b"new edit\n");
        fs::write(b.path(file), b"approved\n").unwrap();
        b.ok(&resolve);
        assert_eq!(b.pending(), 0);
        assert_eq!(b.journal()["applied"], 3);
        assert_eq!(b.journal()["conflict"], Value::Null);
        assert!(!a.path("tools/archive/0000000000000004.json").exists());
        assert_eq!(
            a.calls()
                .iter()
                .filter(|r| r["action"] == "write_new")
                .count(),
            6
        );
        a.ok(&["connector", "run", "pull"]);
        assert_eq!(fs::read(a.path(file)).unwrap(), b"approved\n");
    }

    #[test]
    fn delegated_transfer_requires_ciphertext_readback_and_explicit_detach() {
        let lab = Lab::new();
        lab.transport(true);
        lab.mode("bad_bytes");
        assert!(!lab.run(&["connector", "run", "sync"]).status.success());
        assert!(!lab.path("mirror/0000000000000001.json").exists());
        assert!(!lab.path("tools/archive/0000000000000001.json").exists());
        assert_eq!(lab.calls().last().unwrap()["hook"], "release");
        lab.mode("");
        lab.ok(&["connector", "run", "sync"]);
        let calls = lab.calls();
        assert!(
            calls
                .iter()
                .filter(|x| x["hook"] == "transfer")
                .all(|x| x["handle"] == "use1")
        );
        let publication = calls
            .iter()
            .find(|x| x["action"] == "write_new" && x["name"] == "0000000000000001.json")
            .unwrap();
        assert_eq!(publication["predecessor"].as_str().unwrap().len(), 64);
        assert!(calls.iter().all(
            |c| !c.to_string().contains("local only") && !c.to_string().contains("notes/a.md")
        ));
        assert!(!lab.run(&["connector", "remove"]).status.success());
        assert!(
            !lab.run(&["connector", "set", "team", "direct", "none", "1000"])
                .status
                .success()
        );
        lab.ok(&["connector", "remove", "--keep-local-mirror"]);
        assert_eq!(lab.status()["configured"], false);
    }

    #[test]
    fn a_bundle_lost_at_the_publish_point_cannot_confirm_the_queue() {
        let lab = Lab::new();
        lab.transport(false);
        lab.mode("vanished_bundle");
        let out = lab.run(&["connector", "run", "sync", "--json"]);
        assert!(!out.status.success(), "{out:?}");
        assert!(lab.path("tools/archive/0000000000000001.json").is_file());
        assert_eq!(lab.pending(), 1);
        assert!(!lab.path("mirror/0000000000000001.json").exists());
    }

    #[test]
    fn direct_transport_reconciles_a_lost_acknowledgement_without_replaying() {
        let lab = Lab::new();
        lab.transport(false);
        lab.mode("lost");
        assert!(!lab.run(&["connector", "run", "sync"]).status.success());
        assert!(lab.path("tools/archive/0000000000000001.json").is_file());
        assert!(!lab.path("mirror/0000000000000001.json").exists());
        assert_eq!(lab.pending(), 1);
        lab.mode("");
        lab.ok(&["connector", "run", "status"]);
        assert_eq!(lab.pending(), 1);
        lab.ok(&["connector", "run", "sync"]);
        assert_eq!(lab.pending(), 0);
        let calls = lab.calls();
        assert!(calls.iter().all(|c| c["role"] == "storage"));
        assert_eq!(
            calls.iter().filter(|x| x["action"] == "write_new").count(),
            2
        );
        for entry in fs::read_dir(lab.path("mirror")).unwrap() {
            let file = entry.unwrap();
            assert_eq!(
                fs::read(file.path()).unwrap(),
                fs::read(lab.path("tools/archive").join(file.file_name())).unwrap()
            );
        }
        fs::remove_file(lab.path("tools/archive/0000000000000001.json")).unwrap();
        assert!(!lab.run(&["connector", "run", "sync"]).status.success());
        assert!(lab.path("mirror/0000000000000001.json").is_file());
    }
}
