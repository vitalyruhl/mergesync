# MergeSync

**AI-assisted development.** The project owner sets the goals and makes release decisions. AI assistance is used to write code, design tests and prepare documentation.

MergeSync previews which local files would participate in versioned synchronization. The Rust library and the `mergesync` CLI currently implement read-only discovery. They have no storage backend, saved baseline, network client or background service.

## Try it locally

Build with stable Rust and Cargo. From the repository directory, run `cargo build --locked --release`. The binary is in `target/release` with the usual platform suffix. The examples below assume the binary is on your PATH.

Create a disposable folder named `demo` with these files.

```text
demo/
  .syncignore
  notes/
    .drafts/
      next.md
    README
    cache.db
  src/
    unrelated.rs
```

Put the following rules in `demo/.syncignore`.

```gitignore
/*
!/notes/
/notes/**
!/notes/**/
!/notes/**/*.md
!/notes/README
```

Run both views from the directory containing `demo`.

```sh
mergesync status --project demo --root notes --short
mergesync status --project demo --root notes --json
```

Both views cover `notes/.drafts/next.md` and `notes/README`. Add a new Markdown file in any subdirectory of `notes` and run the commands again. The file count and fingerprint change. Editing an existing file changes the fingerprint even when the count stays the same.

## Local selection

- Choose a local project explicitly. Repeat `--root` for each approved directory. Use exact spelling, project-relative paths and forward slashes. Roots must exist. Overlapping roots produce one entry per file.
- The single UTF-8 `.syncignore` at the project root can narrow the approved scope. Product Git ignores have no effect. The policy size limit is 1 MiB. Without any effective rules or approved roots, the result contains no files.
- Inside the approved trees, unmatched files are eligible by default. For an allowlist, start with `/*` and reopen every required parent as in the example. A rule like `*.*` misses extensionless names.
- The supported [Git ignore](https://git-scm.com/docs/gitignore) subset includes comments, blank lines, `/` anchoring, directory suffixes, `*`, `?`, simple character classes, recursive `**` and ordered `!` exceptions. Matching is case-sensitive, equivalent to testing with `core.ignoreCase=false`. An excluded directory prunes its descendants. Escaped patterns, braces, drive paths, empty path segments and traversal components are unsupported.
- Common build directories, caches, temporary files, databases and indexes are excluded independently of the rules. The scanner rejects unsafe names, case collisions, nested Git checkouts, symlinks, Windows reparse points, multiply linked files and common credential or private key signatures.

Use a stable local directory under your control. This preview cannot guarantee a consistent snapshot during concurrent changes or prevent hostile replacement of parent directories during a scan. Name and key checks cannot identify all secrets. Treat paths and fingerprints as potentially sensitive.

## JSON name filters

[config/selection.json](config/selection.json) defines the defaults bundled at build time. To extend them without rebuilding, save a local JSON file such as `local-rules.json` outside the selected directories.

```json
{
  "excluded": {
    "names": ["generated"],
    "prefixes": ["draft-"],
    "suffixes": [".bak"]
  },
  "sensitive": {
    "suffixes": [".vault"]
  }
}
```

```sh
mergesync status --project demo --root notes --rules local-rules.json --json
```

Only an explicit `--rules` argument loads additional JSON. Relative paths resolve from the current directory. Each optional list contains literal, case-insensitive matches against one filename or directory name. Use UTF-8 and keep the file within 1 MiB. Empty strings, unknown fields, path separators and wildcards are rejected.

An `excluded` match skips the entry and its descendants. A remaining eligible `sensitive` match stops the preview. Neither kind of name is allowed as a root component. Additional rules can only narrow the selection. They cannot enable a blocked path or replace the required project `.syncignore`.

## Output and exit codes

Choose exactly one view. `--short` reports the remote and selection states, file count and first 12 hexadecimal characters of the selection fingerprint. `--json` emits one object with these fields.

| Field | Meaning |
| --- | --- |
| `schema_version` | Integer `1` |
| `remote` | Always `UNCONFIGURED` in this version. No remote freshness claim is possible. |
| `selection` | `NEEDS_ROOTS`, `NEEDS_POLICY` or `READY` |
| `files` | Array sorted by relative UTF-8 `path`, each with a lowercase `sha256` of the original bytes |
| `fingerprint` | SHA-256 of the sorted entries, each encoded as UTF-8 path, a zero byte and the 64 ASCII hex characters of its digest |

Exit code `0` means a successful preview, help or version query. Code `1` indicates `IO_ERROR`, `INVALID_POLICY`, `UNSAFE_PATH` or `SENSITIVE_FILE`. Code `2` means `USAGE`. Errors go to stderr without a partial result. Run `mergesync --help` or `mergesync --version` for CLI information.

## Development

### Branch workflow

Reserve `main` for releases, including during early development. Use `dev-v0.1.x` as the long-lived integration branch. Small changes can go directly there.

For a larger task, create one short-lived branch from the latest `dev-v0.1.x`. Finish and test it, merge it back into `dev-v0.1.x`, then verify integration and the applicable checks. Delete the merged task branch locally and on the remote if present. Only then start the next task branch from the updated `dev-v0.1.x`. Never stack or run task branches in parallel.

### Development versions

Until the first 1.0.0 release candidate, assign the next unused patch version to every testable branch and every subsequent code change, including fixes on the same branch. Update the package version in `Cargo.toml` and the matching entry in `Cargo.lock` together. Rebuilding unchanged code or editing documentation alone keeps the version. Reserve `0.1.0` for the first working CLI and MCP release on a trusted SMB share. After RC1, group changes into patch or minor releases.

Check `mergesync --version` on every test machine. Once the MCP server is available, compare its reported version with the CLI on each machine. Resolve any mismatch before running a shared test.

### Tests

The integration tests use temporary synthetic directories and require Git on PATH. The test filesystem must allow hard links and directory junctions on Windows or symbolic links on Unix.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
```

## License

MergeSync is licensed under [GNU GPL version 3 only](LICENSE) (`GPL-3.0-only`).
