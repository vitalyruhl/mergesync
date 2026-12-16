use mergesync::Status;
use serde_json::json;
use std::{env, path::Path, process::ExitCode};

const HELP: &str = "MergeSync — read-only local status

Usage: mergesync status --project <PATH> [--root <DIR>]... [--rules <JSON_FILE>] (--short | --json)
       mergesync --help | --version

DIR is a project-relative directory with / separators.
Use --rules to extend the default name filters with a local JSON file.
Without roots or a .syncignore policy, only setup status is shown.";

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

fn run(args: &[String]) -> Result<(), (u8, &'static str)> {
    let usage = (2, "USAGE");
    match args {
        [arg] if arg == "--help" || arg == "-h" => println!("{HELP}"),
        [arg] if arg == "--version" || arg == "-V" => {
            println!("mergesync {}", env!("CARGO_PKG_VERSION"))
        }
        [command, rest @ ..] if command == "status" => {
            let mut project = None;
            let mut rules = None;
            let mut roots = Vec::new();
            let mut mode = None;
            let mut flags = rest.iter().map(String::as_str);
            while let Some(flag) = flags.next() {
                let mut value = || flags.next().filter(|s| !s.starts_with('-')).ok_or(usage);
                match flag {
                    "--project" if project.is_none() => project = Some(Path::new(value()?)),
                    "--rules" if rules.is_none() => rules = Some(Path::new(value()?)),
                    "--root" => roots.push(value()?),
                    "--short" | "--json" if mode.is_none() => mode = Some(flag == "--json"),
                    _ => return Err(usage),
                }
            }
            let as_json = mode.ok_or(usage)?;
            let status = mergesync::status_with_rules(project.ok_or(usage)?, &roots, rules)
                .map_err(|e| (1, e.code()))?;
            display(status, as_json);
        }
        _ => return Err(usage),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Result<Vec<_>, _> = env::args_os().skip(1).map(|s| s.into_string()).collect();
    match args.map_err(|_| (2, "USAGE")).and_then(|args| run(&args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, message)) => {
            eprintln!("mergesync: {message}");
            if code == 2 {
                eprintln!("{HELP}");
            }
            ExitCode::from(code)
        }
    }
}
