use mergesync::{
    Error, Status,
    sync::{
        self, Action, Client, Decision,
        config::{Identity, InitMode, Profile},
    },
};
use serde_json::{Value, json};
use std::{env, path::Path, process::ExitCode};

const HELP: &str = "MergeSync — Git-inspired syntax. Use mergesync or the optional ms alias.
New archives created with remote add --init are signed by default.
Use --unsigned only on trusted storage. Existing archives retain their mode.
Manage trust locally. Archives remain plaintext unless encryption is configured before setup.

Project setup:
  mergesync identity show | identity clear
  mergesync audit [--json]  (local, unsigned policy and identity changes)
  mergesync identity set --username NAME [--email EMAIL] [--device NAME] [--agent NAME] [--dry-run]
  Use the same identity flags on fresh ordinary init. Quote '@git' for GitHub or '@localuser' for OS user and host.
  mergesync init [--dry-run | --force | --require-uac] [--id ID] [--project PATH] [--state LOCAL_DIR] [--root DIR]... [--rules JSON_FILE]
  mergesync invite create [--json]
  mergesync access show
  mergesync access set PUBLIC_KEY (read-only | write DIR... [file:PATH]...) (--dry-run | --expect TOKEN)
  mergesync join FILE --target DIR (--dry-run | --expect TOKEN) [--json]
  mergesync add DIR... | remove DIR... | list
  mergesync remote add NAME PATH [--init [--unsigned]] | remote list | remote test NAME | remote remove NAME
  mergesync encryption keygen | encryption configure RECIPIENT_FILE [GROUP] | encryption status
  mergesync encryption recipients | encryption reuse PREVIOUS_PROJECT
  mergesync encryption migrate SOURCE_PROJECT DESTINATION (--dry-run | --expect TOKEN [--dangerous-plaintext])
  mergesync connector set ALIAS direct|HELPER none|PROVIDER TIMEOUT_MS [backup]
  mergesync connector status | connector remove [--keep-local-mirror]
  mergesync connector run status|signing-status|sync|pull|push|restore
  mergesync connector run resolve --reviewed COMMIT
  mergesync connector run pull|sync|push --force --expect TOKEN    shared unsigned plaintext after restart
  mergesync signing status | signing enable HEAD | signing join ARCHIVE REV HEAD PUBLIC_KEY [LEGACY_COUNT]
  mergesync signing trust PUBLIC_KEY | signing rotate HEAD | signing revoke PUBLIC_KEY HEAD
  mergesync remote switch NAME NEW_PATH (--dry-run | --expect TOKEN)
  mergesync remote migrate NAME NEW_PATH (--dry-run | --expect TOKEN)
  mergesync remote reseed NAME NEW_PATH (--dry-run | --dangerous-reseed --expect TOKEN)
  mergesync config list | config get KEY | config set format short|json | config set rules FILE
  mergesync config check | config upgrade --dry-run | config upgrade legacy|include
  mergesync config set require_UAC true|false    requires the installed approval helper

In a configured project or subdirectory:
  mergesync status | diff | coverage | doctor
  mergesync clean scan | clean preview
  mergesync history | log [--since DATE] [--until DATE] [--limit N] [--local]
      [--last 2 weeks | --last 3h] [--time-field captured_at|published_at]
  mergesync history --revision N | --compare FROM TO
Dates are UTC days or RFC 3339 instants. --last replaces both bounds.
  mergesync push [NAME] | sync | pull
  mergesync init --dangerous-reinit    DELETE shared revisions, keep local files
  mergesync pull|sync|push --force --expect TOKEN    decide after a shared restart
  mergesync restore [--revision N] [--temp | --to DIR]
  mergesync save SOURCE DEST [--once | --always] [--dry-run]
  mergesync save list | save test ID | save run ID | save remove ID
  mergesync resolve --reviewed COMMIT
  mergesync push --remote GIT_REMOTE --branch GIT_BRANCH [--branch GIT_BRANCH]...

Signed one-way exchange (experimental, independent of sync profiles):
  mergesync exchange init --state DIR --project ID --source DIR --exchange DIR --file PATH [--file PATH]...
  mergesync exchange preview --state DIR
  mergesync exchange publish --state DIR --expect REVIEW
  mergesync exchange trust --state DIR --project ID --exchange DIR --public-key HEX --head HEX
  mergesync exchange verify --state DIR
  mergesync exchange receive --state DIR --to NEW_DIR
  mergesync routes FILE list|status
  mergesync routes FILE verify|receive|preview NAME
  mergesync routes FILE publish NAME --expect REVIEW
Use absolute directories, relative selected files and a separate private state per role.
Verify publisher key and initial head independently. Signatures provide no confidentiality.

Legacy explicit mode (unsigned):
  mergesync status --project PATH [--root DIR]... [--rules JSON_FILE]
  mergesync init --target EMPTY_DIR --id ID
  mergesync init|sync|status|push|pull|restore|resolve --project PATH --root DIR...
      --state LOCAL_DIR --target DIR --id ID [--rules JSON_FILE]
  mergesync --help | --version

Add --short or --json for output. Use --init on remote add to initialize an empty target.
init --force rechecks a clean local client from zero and keeps unspecified settings.
It never clears shared history or changes another client.
Configured push and sync reconcile both ways. Only push --remote ... --branch ... runs Git push.
Pull receives only on a clean client. Plain restore requires a fresh client.
Use --temp or --to DIR to inspect a separate copy. Remove the folder manually.
Use a project .syncignore, project-relative --root names and local paths for state.";

fn display(status: Status, as_json: bool) {
    if as_json {
        let files: Vec<_> = status
            .files
            .iter()
            .map(|file| json!({"path":file.path, "sha256":file.sha256}))
            .collect();
        println!(
            "{}",
            json!({
                "schema_version":1,
                "remote":status.remote(),
                "selection":status.selection.label(),
                "fingerprint":status.fingerprint(),
                "files":files,
            })
        );
    } else {
        println!(
            "{} {} {} files {:.12}",
            status.remote(),
            status.selection.label(),
            status.files.len(),
            status.fingerprint()
        );
    }
}

type Failure = (u8, &'static str);
const USAGE: Failure = (2, "USAGE");
fn setup_failure(e: Error, json: bool) -> Failure {
    let data = e.diagnostic();
    if json {
        eprintln!("{data}");
    } else {
        eprintln!("mergesync: {}", e.code());
        for field in ["operation", "role", "kind", "next"] {
            if let Some(value) = data[field].as_str() {
                eprintln!("{field}: {value}");
            }
        }
    }
    (if e.code() == "NOT_CONFIGURED" { 2 } else { 1 }, "")
}
fn connector_failure(e: Error, profile: &Profile, as_json: bool) -> Failure {
    if let Error::Reinitialized { token, revision } = &e
        && profile.connector.as_ref().is_some_and(|c| !c.is_backup())
        && profile.signing.is_none()
        && profile.encryption.is_none()
    {
        let next = "Review the restarted archive and local queue. Choose connector run pull, sync or push with --force --expect TOKEN. Pull can delete selected files.";
        if as_json {
            eprintln!(
                "{}",
                json!({"error": e.code(), "revision":revision, "token":token, "next":next})
            );
        } else {
            eprintln!("mergesync: {} revision={revision} token={token}", e.code());
            eprintln!("{next}");
        }
        return (1, "");
    }
    setup_failure(e, as_json)
}

fn failure(e: Error) -> Failure {
    if let Error::Reinitialized { token, revision } = &e {
        eprintln!("Shared history restarted. New revision={revision}. Local files unchanged.");
        eprintln!(
            "mergesync pull --force --expect {token} replaces selected files (empty target deletes them)."
        );
        eprintln!(
            "mergesync sync --force --expect {token} combines independent files and stops on conflicts."
        );
        eprintln!(
            "mergesync push --force --expect {token} replaces the shared selection with this client's files."
        );
    }
    if e.code() == "NOT_CONFIGURED" {
        (2, e.code())
    } else {
        (1, e.code())
    }
}

#[derive(Default)]
struct Args<'a> {
    words: Vec<&'a str>,
    username: Option<&'a str>,
    email: Option<&'a str>,
    device: Option<&'a str>,
    agent: Option<&'a str>,
    project: Option<&'a Path>,
    state: Option<&'a Path>,
    target: Option<&'a Path>,
    rules: Option<&'a Path>,
    id: Option<&'a str>,
    roots: Vec<&'a str>,
    remote: Option<&'a str>,
    branches: Vec<&'a str>,
    revision: Option<usize>,
    compare: Option<(usize, usize)>,
    query: sync::HistoryQuery,
    local: bool,
    temp: bool,
    once: bool,
    always: bool,
    to: Option<&'a Path>,
    reviewed: Option<&'a str>,
    json: Option<bool>,
    create: bool,
    unsigned: bool,
    dangerous_plaintext: bool,
    dry_run: bool,
    reseed: bool,
    force: bool,
    dangerous: bool,
    protected: bool,
    expect: Option<&'a str>,
}

impl<'a> Args<'a> {
    fn parse(cmd: &str, rest: &'a [String]) -> Result<Self, Failure> {
        let mut a = Self::default();
        let history = matches!(cmd, "history" | "log");
        let mut time_field = false;
        let mut flags = rest.iter().map(String::as_str);
        while let Some(flag) = flags.next() {
            let mut value = || {
                flags
                    .next()
                    // An explicit empty root is a rejected path (exit 1).
                    // A missing value is a syntax error (exit 2).
                    .filter(|s| (flag == "--root" || !s.is_empty()) && !s.starts_with('-'))
                    .ok_or(USAGE)
            };
            match flag {
                "--username" if a.username.is_none() => a.username = Some(value()?),
                "--email" if a.email.is_none() => a.email = Some(value()?),
                "--device" if a.device.is_none() => a.device = Some(value()?),
                "--agent" if a.agent.is_none() => a.agent = Some(value()?),
                "--require-uac" if cmd == "init" && !a.protected => a.protected = true,
                "--project" if a.project.is_none() => a.project = Some(Path::new(value()?)),
                "--rules" if a.rules.is_none() => a.rules = Some(Path::new(value()?)),
                "--root" => a.roots.push(value()?),
                "--id" if a.id.is_none() => a.id = Some(value()?),
                "--state" if a.state.is_none() => a.state = Some(Path::new(value()?)),
                "--target" if a.target.is_none() => a.target = Some(Path::new(value()?)),
                "--remote" if cmd == "push" && a.remote.is_none() => a.remote = Some(value()?),
                "--branch" if cmd == "push" => a.branches.push(value()?),
                "--temp" if cmd == "restore" && !a.temp && a.to.is_none() => a.temp = true,
                "--to" if cmd == "restore" && !a.temp && a.to.is_none() => {
                    a.to = Some(Path::new(value()?))
                }
                "--since" if history && a.query.since.is_none() => {
                    a.query.since = Some(value()?.into())
                }
                "--until" if history && a.query.until.is_none() => {
                    a.query.until = Some(value()?.into())
                }
                "--limit" if history && a.query.limit.is_none() => {
                    a.query.limit = Some(value()?.parse().map_err(|_| USAGE)?)
                }
                "--last" if history && a.query.last.is_none() => {
                    let n = value()?;
                    a.query.last = Some(if n.bytes().all(|b| b.is_ascii_digit()) {
                        format!("{n} {}", value()?)
                    } else {
                        n.to_owned()
                    });
                }
                "--local" if history && !a.local => a.local = true,
                "--time-field" if history && !time_field => {
                    time_field = true;
                    a.query.time_field = match value()? {
                        "published_at" => sync::TimeField::PublishedAt,
                        "captured_at" => sync::TimeField::CapturedAt,
                        _ => return Err(USAGE),
                    };
                }
                "--compare" if history && a.compare.is_none() && a.revision.is_none() => {
                    a.compare = Some((
                        value()?.parse().map_err(|_| USAGE)?,
                        value()?.parse().map_err(|_| USAGE)?,
                    ));
                }
                "--revision"
                    if (cmd == "restore" || history)
                        && a.revision.is_none()
                        && a.compare.is_none() =>
                {
                    a.revision = Some(value()?.parse().map_err(|_| USAGE)?)
                }
                "--reviewed" if matches!(cmd, "resolve" | "connector") && a.reviewed.is_none() => {
                    a.reviewed = Some(value()?)
                }
                "--json" | "--short" if a.json.is_none() => a.json = Some(flag == "--json"),
                "--init" if cmd == "remote" && !a.create => a.create = true,
                "--unsigned" if cmd == "remote" && !a.unsigned => a.unsigned = true,
                "--keep-local-mirror" if cmd == "connector" && a.words == ["remove"] => {
                    a.words.push("keep-local-mirror")
                }
                "keep-local-mirror" if cmd == "connector" => return Err(USAGE),
                "--once" if cmd == "save" && !a.once && !a.always => a.once = true,
                "--always" if cmd == "save" && !a.once && !a.always => a.always = true,
                "--dry-run"
                    if matches!(
                        cmd,
                        "remote"
                            | "save"
                            | "config"
                            | "init"
                            | "join"
                            | "access"
                            | "identity"
                            | "encryption"
                    ) && !a.dry_run =>
                {
                    a.dry_run = true
                }
                "--dangerous-reseed" if cmd == "remote" && !a.reseed => a.reseed = true,
                "--force"
                    if matches!(cmd, "init" | "pull" | "sync" | "push" | "connector")
                        && !a.force =>
                {
                    a.force = true
                }
                "--dangerous-reinit" if cmd == "init" && !a.dangerous => a.dangerous = true,
                "--dangerous-plaintext" if cmd == "encryption" && !a.dangerous_plaintext => {
                    a.dangerous_plaintext = true
                }
                "--expect"
                    if matches!(
                        cmd,
                        "pull"
                            | "push"
                            | "sync"
                            | "remote"
                            | "join"
                            | "access"
                            | "encryption"
                            | "connector"
                    ) && a.expect.is_none() =>
                {
                    a.expect = Some(value()?)
                }
                word if !word.is_empty() && !word.starts_with('-') => a.words.push(word),
                _ => return Err(USAGE),
            }
        }
        if history
            && (a.revision.is_some() || a.compare.is_some())
            && (a.local || time_field || a.query != sync::HistoryQuery::default())
        {
            return Err(USAGE);
        }
        Ok(a)
    }

    fn explicit(&self) -> bool {
        self.project.is_some()
            || self.state.is_some()
            || self.id.is_some()
            || self.target.is_some()
            || self.rules.is_some()
            || !self.roots.is_empty()
    }
}

fn print_value(value: &Value, as_json: bool) {
    if !as_json && let Some(s) = value.as_str() {
        println!("{s}");
    } else if as_json {
        println!("{value}");
    } else {
        println!("{value:#}");
    }
}

fn project_command(
    cmd: &str,
    args: &Args,
    profile: &mut Profile,
    as_json: bool,
) -> Result<(), Failure> {
    let words = args.words.as_slice();
    if cmd == "connector" && args.reviewed.is_some() && words != ["run", "resolve"] {
        return Err(USAGE);
    }
    if args.unsigned && !args.create || args.create && !matches!(words, ["add", _, _]) {
        return Err(USAGE);
    }
    match (cmd, words) {
        ("connector", ["run", "signing-status"]) => {
            // Use the ordinary read-only provider protocol and verify the
            // refreshed archive before returning a checkpoint to the caller.
            let report = profile
                .with_connector("status", || profile.signing_status())
                .map_err(|e| connector_failure(e, profile, as_json))?;
            print_value(&report, as_json);
        }
        ("connector", ["run", operation]) => {
            let action = match *operation {
                "sync" if args.force => Action::Adopt(Decision::Sync, args.expect.ok_or(USAGE)?),
                "push" if args.force => Action::Adopt(Decision::Push, args.expect.ok_or(USAGE)?),
                "pull" if args.force => Action::Adopt(Decision::Pull, args.expect.ok_or(USAGE)?),
                "status" => Action::Status,
                "sync" | "push" => Action::Sync,
                "pull" => Action::Pull,
                "restore" => Action::Restore(None),
                "resolve" => Action::Resolve(args.reviewed.ok_or(USAGE)?),
                _ => return Err(USAGE),
            };
            let report = profile
                .with_connector(if args.force { "adopt" } else { operation }, || {
                    profile.client(None)?.execute_configured(action)
                })
                .map_err(|e| connector_failure(e, profile, as_json))?;
            print_value(&json!(report), as_json);
        }
        ("connector", args) => print_value(
            &profile
                .connector_command(args)
                .map_err(|e| setup_failure(e, as_json))?,
            as_json,
        ),
        ("encryption", args) => print_value(
            &profile
                .encryption_command(args)
                .map_err(|e| setup_failure(e, as_json))?,
            as_json,
        ),
        ("signing", args) => print_value(
            &profile
                .signing_command(args)
                .map_err(|e| setup_failure(e, as_json))?,
            as_json,
        ),
        ("save", ["list"]) if !args.once && !args.always && !args.dry_run => {
            print_value(&profile.list_saves(), as_json);
        }
        ("save", [op @ ("test" | "run" | "remove"), id]) => {
            if args.once || args.always || args.dry_run {
                return Err(USAGE);
            }
            if *op == "remove" {
                profile.remove_save(id).map_err(failure)?;
                print_value(&json!({"removed":id}), as_json);
            } else {
                print_value(
                    &profile.run_save(id, *op == "test").map_err(failure)?,
                    as_json,
                );
            }
        }
        ("save", [source, dst]) => {
            let report = if args.always {
                profile.register_save(Path::new(source), Path::new(dst), args.dry_run)
            } else {
                profile.save_once(Path::new(source), Path::new(dst), args.dry_run)
            }
            .map_err(failure)?;
            print_value(&report, as_json);
        }
        ("add" | "remove", [_, ..]) => {
            profile.edit_roots(words, cmd == "add").map_err(failure)?;
            print_value(&json!(profile.roots), as_json);
        }
        ("list", []) => {
            if as_json {
                println!("{}", json!(profile.roots));
            } else {
                for item in &profile.roots {
                    println!("{item}");
                }
            }
        }
        ("remote", ["reseed", name, path]) => {
            let report = profile
                .reseed_remote(name, Path::new(path), args.expect)
                .map_err(failure)?;
            print_value(&report, as_json);
        }
        ("remote", ["migrate", name, path]) => {
            let report = profile
                .migrate_remote(name, Path::new(path), args.expect)
                .map_err(failure)?;
            print_value(&report, as_json);
        }
        ("remote", ["switch", name, path]) => {
            let report = profile
                .switch_remote(name, Path::new(path), args.expect)
                .map_err(failure)?;
            print_value(&json!(report), as_json);
        }
        ("remote", ["add", name, path]) => {
            if args.create && !args.unsigned {
                profile
                    .create_signed_remote(name, Path::new(path))
                    .map_err(failure)?;
            } else {
                profile
                    .add_remote(name, Path::new(path), args.create)
                    .map_err(|e| setup_failure(e, as_json))?;
            }
            print_value(&json!(profile.remote), as_json);
        }
        ("remote", ["remove", name]) => {
            profile.remove_remote(name).map_err(failure)?;
            print_value(&json!("REMOVED"), as_json);
        }
        ("remote", ["test", name]) => {
            profile.test_remote(name).map_err(failure)?;
            print_value(&json!("OK"), as_json);
        }
        ("remote", [] | ["list"]) => {
            if as_json {
                println!("{}", json!(profile.remote));
            } else if let Some(remote) = &profile.remote {
                println!("{}\t{}", remote.name, remote.target.display());
            }
        }
        ("clean", [mode @ ("scan" | "preview")]) => print_value(
            &profile.clean_report(*mode == "preview").map_err(failure)?,
            as_json,
        ),
        ("config", ["upgrade"]) if !args.dry_run => {
            use std::io::{self, IsTerminal, Write};
            let preview = profile.upgrade_preview().map_err(failure)?;
            print_value(&preview, as_json);
            if as_json || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
                return Ok(());
            }
            eprint!(
                "Nested .syncignore files: keep legacy exclusions, include as data for compatible peers, or cancel [legacy/include/cancel]? "
            );
            io::stderr().flush().map_err(|_| (1, "IO_ERROR"))?;
            let mut answer = String::new();
            io::stdin()
                .read_line(&mut answer)
                .map_err(|_| (1, "IO_ERROR"))?;
            let include = match answer.trim() {
                "include" => true,
                "legacy" => false,
                _ => return Ok(()),
            };
            profile
                .upgrade(include, Some(&preview["review"]))
                .map_err(failure)?;
            println!("SAVED");
        }
        ("config", ["upgrade"]) if args.dry_run => {
            print_value(&profile.upgrade_preview().map_err(failure)?, as_json)
        }
        ("config", ["upgrade", choice @ ("legacy" | "include")]) => {
            profile
                .upgrade(*choice == "include", None)
                .map_err(failure)?;
            print_value(&json!("SAVED"), as_json);
        }
        ("config", [] | ["list"]) => print_value(&json!(profile), as_json),
        ("config", ["get", key]) => {
            let value = json!(profile);
            print_value(value.get(key).ok_or((1, "UNKNOWN_SETTING"))?, as_json);
        }
        ("config", ["set", key, value]) => {
            profile.set(key, value).map_err(failure)?;
            print_value(&json!("SAVED"), as_json);
        }
        ("doctor", []) => {
            let client = profile.client(None).map_err(failure)?;
            let info = client.doctor_configured().map_err(failure)?;
            print_value(
                &json!({"config":profile.location(),"project_id":profile.id,"project":profile.project,"status":info}),
                as_json,
            );
        }
        ("coverage", []) => print_value(&profile.coverage_report().map_err(failure)?, as_json),
        ("diff", []) => {
            let changes = profile.local_diff().map_err(failure)?;
            let warning = changes.deletion_warning();
            if as_json {
                let mut data = json!(changes);
                if let Some(warning) = warning {
                    data["warning"] = json!(warning);
                }
                println!("{data}");
            } else {
                if let Some(warning) = warning {
                    eprintln!(
                        "{warning} Review deletions and run mergesync coverage before transfer."
                    );
                }
                for (symbol, paths) in [
                    ("A", changes.added),
                    ("M", changes.modified),
                    ("D", changes.deleted),
                ] {
                    for path in paths {
                        println!("{symbol}\t{path}");
                    }
                }
            }
        }
        ("log" | "history", []) => {
            if let Some((from, to)) = args
                .compare
                .map(|(a, b)| (Some(a), b))
                .or_else(|| args.revision.map(|n| (None, n)))
            {
                let detail = profile.revision_detail(to, from).map_err(failure)?;
                print_value(&json!(detail), as_json);
                return Ok(());
            }
            let log = profile
                .client(None)
                .map_err(failure)?
                .query_history(&args.query)
                .map_err(failure)?;
            let display = |t: chrono::DateTime<chrono::Utc>| {
                if args.local {
                    t.with_timezone(&chrono::Local).to_rfc3339()
                } else {
                    t.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
                }
            };
            if as_json {
                let mut out = json!(log);
                if args.local {
                    for (i, e) in log.iter().enumerate() {
                        out[i]["captured_at"] = json!(display(e.captured_at));
                        out[i]["published_at"] = json!(e.published_at.map(display));
                    }
                }
                println!("{out}");
            } else {
                for entry in log {
                    println!(
                        "{} {:.12} {} captured_at={} published_at={} signer={} author={}",
                        entry.revision,
                        entry.commit,
                        entry.mode,
                        display(entry.captured_at),
                        entry
                            .published_at
                            .map(display)
                            .unwrap_or_else(|| "unknown".into()),
                        entry.signer.as_deref().unwrap_or("unsigned"),
                        json!(entry.author)
                    );
                }
            }
        }
        _ => return Err(USAGE),
    }
    Ok(())
}

fn run(args: &[String]) -> Result<(), Failure> {
    let Some((cmd, rest)) = args.split_first() else {
        println!(
            "MergeSync {}\nSynchronize selected project knowledge across devices.\n\nGetting started\n  mergesync init\n  mergesync status\n  mergesync --help\n\nhttps://github.com/vitalyruhl/mergesync",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    };
    let cmd = cmd.as_str();
    match cmd {
        "exchange" | "routes" => {
            let (options, json) = match rest.split_last() {
                Some((flag, options)) if flag == "--json" => (options, true),
                _ => (rest, false),
            };
            let report = if cmd == "routes" {
                let (file, args) = options.split_first().ok_or(USAGE)?;
                let routes =
                    mergesync::exchange::routes::Routes::load(Path::new(file)).map_err(failure)?;
                match args
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .as_slice()
                {
                    ["list"] => routes.list(),
                    ["status"] => {
                        let report = routes.status();
                        if !json {
                            println!(
                                "{:<20} {:<12} {:>6} {:>10}   STATUS",
                                "CHANNEL", "ROLE", "LOCAL", "AVAILABLE"
                            );
                            for row in report["routes"].as_array().expect("route list") {
                                let number = |field: &str| {
                                    row[field]
                                        .as_u64()
                                        .map_or_else(|| "-".into(), |v| v.to_string())
                                };
                                println!(
                                    "{:<20} {:<12} {:>6} {:>10}   {}",
                                    row["name"].as_str().unwrap(),
                                    row["role"].as_str().unwrap(),
                                    number("local"),
                                    number("available"),
                                    row["error"]
                                        .as_str()
                                        .unwrap_or_else(|| row["status"].as_str().unwrap())
                                );
                            }
                            return Ok(());
                        }
                        report
                    }
                    [op @ ("verify" | "receive" | "preview"), name] => {
                        routes.run(name, op, None).map_err(failure)?
                    }
                    ["publish", name, "--expect", token] => {
                        routes.run(name, "publish", Some(token)).map_err(failure)?
                    }
                    _ => return Err(USAGE),
                }
            } else {
                mergesync::exchange::run(options).map_err(failure)?
            };
            print_value(&report, json);
            return Ok(());
        }
        #[cfg(windows)]
        "__wsl-publish" => {
            let created = sync::receive_wsl_publication(rest).map_err(failure)?;
            println!("{}", if created { "CREATED" } else { "EXISTS" });
            return Ok(());
        }
        "--help" | "-h" if rest.is_empty() => {
            println!("{HELP}");
            return Ok(());
        }
        "--version" | "-V" if rest.is_empty() => {
            println!("mergesync {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        "init" | "add" | "remove" | "remote" | "list" | "config" | "status" | "sync" | "push"
        | "pull" | "doctor" | "log" | "history" | "diff" | "restore" | "resolve" | "save"
        | "clean" | "coverage" | "signing" | "encryption" | "connector" | "invite" | "join"
        | "access" | "identity" | "audit" => {}
        _ => return Err(USAGE),
    }
    let a = Args::parse(cmd, rest)?;
    let json = a.json.unwrap_or(false);
    let labels = [a.username, a.email, a.agent, a.device]
        .iter()
        .any(Option::is_some);
    let author = if labels {
        if !(cmd == "identity" && a.words.as_slice() == ["set"] && !a.explicit()
            || cmd == "init"
                && !a.protected
                && !a.force
                && !a.dangerous
                && a.target.is_none()
                && a.words.is_empty())
        {
            return Err(USAGE);
        }
        Some(
            Identity::resolve(a.username.ok_or(USAGE)?, a.email, a.device, a.agent)
                .map_err(|e| setup_failure(e, json))?,
        )
    } else {
        None
    };
    if cmd == "audit" {
        if a.explicit() || !a.words.is_empty() {
            return Err(USAGE);
        }
        let audit = Profile::load()
            .and_then(|p| p.audit())
            .map_err(|e| setup_failure(e, json))?;
        print_value(&audit, json);
        return Ok(());
    }
    if cmd == "identity" {
        if a.explicit() {
            return Err(USAGE);
        }
        let mut profile = Profile::load().map_err(|e| setup_failure(e, json))?;
        if profile.require_uac {
            return Err(setup_failure(
                mergesync::Error::Sync("PROTECTED_IDENTITY_UNSUPPORTED"),
                json,
            ));
        }
        match a.words.as_slice() {
            ["show"] if !a.dry_run => {}
            ["set"] if labels && a.dry_run => {
                print_value(
                    &json!({"dry_run":true,"author":author,"shared_with":"all_archive_readers"}),
                    json,
                );
                return Ok(());
            }
            ["set"] if labels => profile
                .set_identity(author)
                .map_err(|e| setup_failure(e, json))?,
            ["clear"] if !a.dry_run => profile
                .set_identity(None)
                .map_err(|e| setup_failure(e, json))?,
            _ => return Err(USAGE),
        }
        print_value(&profile.identity(), json);
        return Ok(());
    }
    if cmd == "encryption" && (a.dry_run || a.expect.is_some() || a.dangerous_plaintext) {
        let ["migrate", source, dst] = a.words.as_slice() else {
            return Err(USAGE);
        };
        if a.explicit() || a.dry_run == a.expect.is_some() || (a.dry_run && a.dangerous_plaintext) {
            return Err(USAGE);
        }
        let mut profile = Profile::load().map_err(failure)?;
        let result = profile
            .migrate_protection(
                Path::new(source),
                Path::new(dst),
                a.expect,
                a.dangerous_plaintext,
            )
            .map_err(|e| setup_failure(e, json))?;
        print_value(&result, json);
        return Ok(());
    }
    if cmd == "access" {
        if a.explicit() {
            return Err(USAGE);
        }
        let mut profile = Profile::load().map_err(|e| setup_failure(e, json))?;
        let result = match a.words.as_slice() {
            ["show"] if !a.dry_run && a.expect.is_none() => profile.access_report(),
            ["set", key, mode, paths @ ..] if a.dry_run != a.expect.is_some() => {
                profile.set_access(key, mode, paths, a.expect)
            }
            _ => return Err(USAGE),
        }
        .map_err(|e| setup_failure(e, json))?;
        print_value(&result, json);
        return Ok(());
    }
    if cmd == "invite" {
        if a.words.as_slice() != ["create"] || a.explicit() {
            return Err(USAGE);
        }
        let report = Profile::load()
            .and_then(|p| p.invitation())
            .map_err(|e| setup_failure(e, json))?;
        println!("{report}");
        return Ok(());
    }
    if cmd == "join" {
        let [file] = a.words.as_slice() else {
            return Err(USAGE);
        };
        if a.dry_run == a.expect.is_some()
            || a.id.is_some()
            || a.state.is_some()
            || !a.roots.is_empty()
            || a.rules.is_some()
            || a.project.is_some()
        {
            return Err(USAGE);
        }
        let report = Profile::join(Path::new(file), a.target.ok_or(USAGE)?, a.expect)
            .map_err(|e| setup_failure(e, json))?;
        print_value(&report, json);
        return Ok(());
    }
    if cmd == "init" && a.dry_run {
        if a.force || a.protected || a.dangerous || a.target.is_some() || !a.words.is_empty() {
            return Err(USAGE);
        }
        let mut report = Profile::preview_init(a.project, a.id, a.state, &a.roots, a.rules)
            .map_err(|e| setup_failure(e, json))?;
        if author.is_some() {
            report["author"] = json!(author);
        }
        print_value(&report, json);
        return Ok(());
    }
    if a.protected && (a.force || a.dangerous) {
        return Err(USAGE);
    }
    if a.dangerous && (a.explicit() || !a.words.is_empty() || a.force) {
        return Err(USAGE);
    }
    if cmd == "config" && a.dry_run && a.words.as_slice() != ["upgrade"] {
        return Err(USAGE);
    }
    if cmd == "remote" {
        let recovery = matches!(a.words.as_slice(), ["reseed", _, _]);
        if a.reseed != (recovery && a.expect.is_some()) {
            return Err(USAGE);
        }
        let cutover = recovery || matches!(a.words.as_slice(), ["switch" | "migrate", _, _]);
        if cutover != (a.dry_run || a.expect.is_some()) || (a.dry_run && a.expect.is_some()) {
            return Err(USAGE);
        }
    } else if cmd == "connector" && (a.force || a.expect.is_some()) {
        if !a.force
            || a.expect.is_none()
            || !matches!(a.words.as_slice(), ["run", "pull" | "sync" | "push"])
        {
            return Err(USAGE);
        }
    } else if cmd != "init"
        && (a.force || a.expect.is_some())
        && (!a.force
            || a.expect.is_none()
            || a.explicit()
            || !a.words.is_empty()
            || a.remote.is_some()
            || !a.branches.is_empty())
    {
        return Err(USAGE);
    }
    if cmd == "init" && !a.dangerous {
        if !a.words.is_empty() {
            return Err(USAGE);
        }
        if let Some(target) = a.target
            && !a.force
            && !a.protected
            && a.project.is_none()
            && a.state.is_none()
            && a.roots.is_empty()
            && a.rules.is_none()
        {
            let id = a.id.ok_or(USAGE)?;
            match Profile::load() {
                Ok(_) => return Err((1, "ALREADY_CONFIGURED")),
                Err(Error::Sync("NOT_CONFIGURED")) => {}
                Err(err) => return Err(failure(err)),
            }
            sync::init(target, id).map_err(failure)?;
            if json {
                println!(
                    "{}",
                    json!({"project":id,"mode":"UNSIGNED_PLAINTEXT","revision":0})
                );
            } else {
                println!("INITIALIZED UNSIGNED_PLAINTEXT");
            }
        } else {
            let mode = if a.force {
                InitMode::Force
            } else if a.protected {
                InitMode::Protected
            } else {
                InitMode::Ordinary
            };
            let mut profile =
                Profile::init(a.project, a.id, a.state, &a.roots, a.rules, a.target, mode)
                    .map_err(|e| setup_failure(e, json))?;
            if author.is_some() {
                profile
                    .set_identity(author)
                    .map_err(|e| setup_failure(e, json))?;
            }
            if a.json.unwrap_or(profile.format == "json") {
                println!("{}", json!(profile));
            } else if a.force {
                println!(
                    "Reinitialized {} locally. Shared history unchanged.",
                    profile.id
                );
            } else {
                println!(
                    "Initialized {} in {}",
                    profile.id,
                    profile.location().display()
                );
            }
        }
        return Ok(());
    }
    if cmd == "status"
        && let Some(project) = a.project
        && a.state.is_none()
        && a.id.is_none()
        && a.target.is_none()
        && a.words.is_empty()
    {
        let local = mergesync::status_with_rules(project, &a.roots, a.rules).map_err(failure)?;
        display(local, json);
        return Ok(());
    }
    let configured = !a.explicit();
    if a.temp || a.to.is_some() {
        if !configured || !a.words.is_empty() {
            return Err(USAGE);
        }
        let profile = Profile::load().map_err(failure)?;
        let report = profile
            .inspect_revision(a.revision, a.to)
            .map_err(failure)?;
        if a.json.unwrap_or(profile.format == "json") {
            println!("{}", json!(report));
        } else {
            println!("{}", report.path.display());
        }
        return Ok(());
    }
    if configured && cmd == "config" && a.words.as_slice() == ["check"] {
        print_value(&Profile::diagnose().map_err(failure)?, json);
        return Ok(());
    }
    let mut profile = if configured {
        Some(Profile::load().map_err(failure)?)
    } else {
        None
    };
    let as_json = a
        .json
        .unwrap_or_else(|| profile.as_ref().is_some_and(|p| p.format == "json"));
    if !matches!(
        cmd,
        "status" | "sync" | "restore" | "resolve" | "push" | "pull" | "init"
    ) {
        return project_command(cmd, &a, profile.as_mut().ok_or(USAGE)?, as_json);
    }
    let name = match a.words.as_slice() {
        [] => None,
        [name]
            if configured
                && matches!(cmd, "push" | "pull" | "sync")
                && a.remote.is_none()
                && a.branches.is_empty() =>
        {
            Some(*name)
        }
        _ => return Err(USAGE),
    };
    let client = if let Some(profile) = &profile {
        if cmd == "status" && profile.remote.is_none() {
            let local = profile.selected_status().map_err(failure)?;
            display(local, as_json);
            return Ok(());
        }
        profile.client(name).map_err(failure)?
    } else {
        Client {
            encryption: None,
            signing: None,
            id: a.id.ok_or(USAGE)?,
            project: a.project.ok_or(USAGE)?,
            roots: a.roots,
            rules: a.rules,
            nested_ignore: false,
            state: a.state.ok_or(USAGE)?,
            target: a.target.ok_or(USAGE)?,
        }
    };
    if client.roots.is_empty() {
        return Err((2, "NEEDS_ROOTS"));
    }
    let action = match cmd {
        "init" if a.dangerous => Action::Restart,
        "pull" if a.force => Action::Adopt(Decision::Pull, a.expect.ok_or(USAGE)?),
        "push" if a.force => Action::Adopt(Decision::Push, a.expect.ok_or(USAGE)?),
        "sync" if a.force => Action::Adopt(Decision::Sync, a.expect.ok_or(USAGE)?),
        "status" => Action::Status,
        "sync" => Action::Sync,
        "pull" => Action::Pull,
        "restore" => Action::Restore(a.revision),
        "resolve" => Action::Resolve(a.reviewed.ok_or(USAGE)?),
        "push" if a.remote.is_none() && a.branches.is_empty() => Action::Sync,
        "push" if !a.branches.is_empty() => Action::Push {
            remote: a.remote.ok_or(USAGE)?,
            branches: a.branches,
        },
        _ => return Err(USAGE),
    };
    let r = if configured {
        client.execute_configured(action)
    } else {
        client.execute(action)
    }
    .map_err(|e| {
        if e.code() == "WRITE_DENIED"
            || matches!(
                e,
                Error::Setup {
                    role: "signing_key",
                    ..
                }
            )
        {
            setup_failure(e, as_json)
        } else {
            failure(e)
        }
    })?;
    if as_json {
        println!("{}", json!(r));
    } else {
        println!(
            "{} {} revision={} applied={} pending={} local_changed={} push={} missed_capture={} conflict={}",
            r.remote,
            r.mode,
            r.revision.map_or("?".into(), |n| n.to_string()),
            r.applied,
            r.pending,
            r.local_changed,
            r.product_push.unwrap_or("-"),
            r.missed_capture,
            r.conflict.as_deref().unwrap_or("-")
        );
        for save in &r.saves {
            println!(
                "save {} {} {}",
                save.id,
                save.status,
                save.error.unwrap_or("")
            );
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Result<Vec<_>, _> = env::args_os().skip(1).map(|s| s.into_string()).collect();
    match args.map_err(|_| USAGE).and_then(|args| run(&args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, "")) => ExitCode::from(code),
        Err((code, message)) => {
            eprintln!("mergesync: {message}");
            match message {
                "USAGE" => eprintln!("{HELP}"),
                "NOT_CONFIGURED" => eprintln!("Run mergesync init in the project first."),
                "AUTHORIZATION_REQUIRED" => {
                    eprintln!("Use an interactive terminal for OS approval.")
                }
                "APPROVAL_HELPER_MISSING" => {
                    eprintln!("Install the matching protected MergeSync approval helper first.")
                }
                "TARGET_CHANGED" => {
                    eprintln!("Run mergesync status and review the new target before retrying.")
                }
                "SWITCH_PENDING" => eprintln!(
                    "Repeat the original remote switch with its reviewed path and --expect token to finish recovery."
                ),
                "RESEED_PENDING" => eprintln!(
                    "Preserve the retired state. If activation was interrupted, repeat the reviewed remote reseed with --dangerous-reseed and its --expect token."
                ),
                "MIGRATION_PENDING" => eprintln!(
                    "Keep writers paused and resume the original remote migrate command with its --expect token."
                ),
                "SYNC_BEFORE_RESET" => eprintln!(
                    "Finish synchronization and review the latest revision before deleting shared history."
                ),
                "RESET_COMMITTED_CLEANUP_INCOMPLETE" => eprintln!(
                    "The shared reset took effect. Some previous files may remain. Inspect storage before proceeding."
                ),
                "ALREADY_CONFIGURED" => eprintln!(
                    "Inspect mergesync config list. Use mergesync init --force to restart this client only and keep unspecified settings."
                ),
                "PENDING_WORK" => eprintln!(
                    "Check mergesync status and finish pending transfers, recovery or conflict resolution before reinitializing."
                ),
                "LOCAL_CHANGES" => {
                    eprintln!("Review mergesync diff and sync or back up your changes first.")
                }
                "DIVERGED_HISTORY" => eprintln!(
                    "Shared history was replaced or shortened. Check the target and restore a verified backup. No automatic overwrite."
                ),
                "NO_REMOTE" => eprintln!(
                    "Use mergesync remote add origin PATH for an existing target, or append --init for an empty one."
                ),
                "NEEDS_ROOTS" => eprintln!("Select directories with mergesync add DIR..."),
                "SELECTION_REQUIRED" => {
                    eprintln!("Check the project .syncignore and selected roots.")
                }
                _ => {}
            }
            ExitCode::from(code)
        }
    }
}
