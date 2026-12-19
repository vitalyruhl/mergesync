# Settings and file selection

[Overview](../README.md) · [Permissions](permissions.md) · [Two-client example](workflows/insecure.md)

## Local profile

Each checkout has a host-local `config.json` and a private state directory. Defaults are under `%LOCALAPPDATA%\MergeSync` on Windows and `$XDG_STATE_HOME/MergeSync` or `~/.local/state/MergeSync` on Linux. An absolute `MERGESYNC_HOME` overrides the base. Keep it outside projects and targets. To reuse an explicit client, run `mergesync init --project PATH --id ID --root notes --state LOCAL_DIR --target TARGET` with its existing settings and rules. Use project-relative names for `--root`. The CLI never loads a destination from synchronized files.

Run commands from the project or a subdirectory. Discovery walks upward to the closest local binding, `.git` or `.syncignore`. Use `mergesync init --project PATH` to select a root explicitly. The default ID is the directory name when valid. Supply `--id` for names containing spaces or non-ASCII characters.

`mergesync add` saves directory selections. There is no per-file staging step. From the project root, select specific directories instead of `mergesync add .` (the project root is refused). All matching new files below those directories appear in `mergesync diff` and participate in the next `mergesync sync` or `mergesync push`. A regular `mergesync pull` stops with `LOCAL_CHANGES` if a new selected file exists only on this client. Use `mergesync sync` to reconcile independent additions. Competing new contents at the same path produce a conflict and preserve both versions.

**Git overlap.** MergeSync uses the selected working files, including untracked, Git-ignored or Git-tracked paths. A received deletion removes a selected working file even when Git tracks it. Product Git's index and commits stay unchanged. A staged edit remains staged with a separate working-tree deletion. Exclude files in `.syncignore` or keep them outside the selected directories if only Git should manage them. Review your selection before syncing. Keep other writers paused throughout the transfer.

## Preview before connecting a target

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

[config/selection.json](../config/selection.json) defines the defaults bundled at build time. To extend them without rebuilding, save a local JSON file such as `local-rules.json` outside the selected directories.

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

Use `--rules` or `mergesync config set rules FILE` to select additional JSON. Relative file paths resolve from the current directory. Each optional list contains literal, case-insensitive matches against one filename or directory name. Use UTF-8 and keep the file within 1 MiB. Empty strings, unknown fields, path separators and wildcards are rejected.

An `excluded` match skips the entry and its descendants. A remaining eligible `sensitive` match stops the preview. Neither kind of name is allowed as a root component. Additional rules can only narrow the selection. They cannot enable a blocked path or replace the required project `.syncignore`.

## Configure the checkout

After initialization, inspect the settings from inside the project.

```sh
mergesync config list
mergesync config get state
mergesync config set format json
mergesync status --short
mergesync config set format short
```

The current `config set` keys are `format`, `rules` and the experimental `require_UAC` (default `false`). Use the [approval guide](permissions.md) for protected profiles. Choose rules before the first capture. Keep the same roots, policy bytes and extra rules across devices. A changed scope blocks synchronization with the existing history. Additional output flags apply to a single command.

## Nested policies and upgrades in 0.3.0-dev.1

The root `.syncignore` controls selection. A nested file with that exact name can be stored as ordinary data in an opted-in profile. Its rules never affect siblings. Parent exclusions, additional name filters and sensitive file checks still apply. Directories with that name are excluded. From inside a nested folder, an eligible marker can lead to the configured parent. A child binding, a Git boundary or an excluded marker stops that lookup. Initialize a separate project with an explicit project path.

Run these read-only commands from the configured root.

```sh
mergesync config check --json
mergesync config upgrade --dry-run
```

The preview shows the current schema, whether a choice is missing, the number of eligible nested files, up to 50 paths and whether the client has a journal. The diagnostic distinguishes missing fields, unknown fields, future schemas, invalid data and absent bindings. Inspect the JSON even when the diagnostic command succeeds. An unreadable or untrusted binding can still fail before diagnosis.

Use `mergesync config upgrade` in a terminal to review and choose. Without a terminal or with `--json`, that command only previews. The explicit commands below change the host-local profile. Stop other writers and preserve an independent copy of the old configuration first.

| Choice | Effect |
| --- | --- |
| Cancel or leave the profile alone | Keep schema 1 and the original selection, including compatibility with v0.2.0. |
| `mergesync config upgrade legacy` | Store the old exclusion explicitly in schema 2. Archive compatibility is unchanged. |
| `mergesync config upgrade include` | Store the new behavior in schema 2. Use a fresh compatible profile and archive, or join a history already created with the new selection. |

Both explicit choices require a new client to read the upgraded local profile. Keep the v0.2.0 client on its own schema 1 profile. Explicit commands using separate project, state and root arguments retain legacy selection. Restart the MCP server after changing the profile.

Changing the selection identity on an established history fails with `SCOPE_CHANGED`. Preserve the original profile, state and target for old revisions. For a separate new history, use a fresh checkout, client state and empty target, opt in before the first capture and verify a fresh restore. Do not mix peer modes or reset history to clear this error. No in-place rewrite or automatic backfill of earlier snapshots is available. To return to the prior history use its unchanged client and matching profile.

## Publishing from WSL to an existing SMB archive

Some Windows shares mounted with DrvFS allow reads and ordinary renames but reject both hard links and atomic no-replace renames from Linux. A failed publication can leave a local commit pending. Keep the client state, check `mergesync status --json` and avoid a reset. Use a transport that preserves the first writer's claim.

Starting in 0.3.0-dev.2, an optional bridge uses the matching Windows CLI to publish ordinary bundles and numbered manifests. It requires WSL interoperability, `/usr/bin/wslpath`, an existing trusted archive, an authenticated Windows connection and a trusted local installation protected from modification. Use a separate local copy with a single hard link. A Cargo output linked to another build path can trigger `UNSAFE_PATH`. Verify the Windows executable's SHA-256 independently. Use a shell scoped to this project. Replace all three example values.

```sh
export MERGESYNC_WSL_PUBLISHER=/mnt/c/Tools/MergeSync/example/mergesync.exe
export MERGESYNC_WSL_PUBLISHER_SHA256='<verified 64-character SHA-256>'
export MERGESYNC_WSL_TARGET='\\server\share\test\archive'
mergesync status --json
mergesync sync --json
unset MERGESYNC_WSL_PUBLISHER MERGESYNC_WSL_PUBLISHER_SHA256 MERGESYNC_WSL_TARGET
```

The target must equal the exact UNC directory returned by `wslpath -w` for the configured archive. Keep these values outside the project and archive. Use the same version on both sides. A partial setting, a different path or a failed digest check stops publication. With all three variables absent, native publication remains the default.

Linux performs selection, merge and final verification. The local Windows process receives each archive object on standard input and checks its digest, project marker and output name. Windows writes without replacing an occupied file. The bridge does not install software, mount shares, acquire credentials or handle initialization, migration, reset or local configuration edits. Use an existing supported client to initialize a new target. Storage remains plaintext. The profile determines whether revisions require signatures. After a failure, check the target and pending status before retrying. Do not remove shared files to clear a pending operation.

## Reviewing selected notes

```sh
mergesync clean scan --json
mergesync clean preview --json
```

Both commands are local and read-only. Preview adds the selection fingerprint and an empty deletion list. Review the paths and line numbers before changing anything. An unresolved link can point outside the current selection. Identical bytes can belong to distinct documents. The scanner never follows Markdown links, calls a model, rewrites notes or deletes files.

The report covers duplicate nonempty files, empty files, simple relative inline Markdown links ending in `.md`, completed checkboxes and repeated task IDs such as `T17`. For potential contradictions it compares simple `key: value` lines in a leading Markdown block delimited by `---`. A matching `scope` is required. The optional `identity`, `period` and `version` must also match. Only locations are returned. This is a limited text comparison. It cannot resolve conflicts in prose or parse arbitrary YAML.

The report stops at 100 findings or an internal size limit. Check `truncated` and `skipped_markdown`. Text analysis is limited to UTF-8 `.md` files up to 1 MiB each and 16 MiB combined. Ordinary selection and hashing still cover the whole approved tree.

## Local preview output and exit codes

Use at most one output flag. The default is `--short` unless configured otherwise. For `status` without a configured target, `--short` reports the remote and selection states, file count and first 12 hexadecimal characters of the selection fingerprint. `--json` emits one object with these fields.

| Field | Meaning |
| --- | --- |
| `schema_version` | Integer `1` |
| `remote` | `UNCONFIGURED` in local preview mode. No remote freshness claim is possible. |
| `selection` | `NEEDS_ROOTS`, `NEEDS_POLICY` or `READY` |
| `files` | Array sorted by relative UTF-8 `path`, each with a lowercase `sha256` of the original bytes |
| `fingerprint` | SHA-256 of the sorted entries, each encoded as UTF-8 path, a zero byte and the 64 ASCII hex characters of its digest |

Exit code `0` means the command completed. Inspect status fields for availability and pending work. Code `1` indicates an operational error such as `IO_ERROR`, `INVALID_POLICY`, `UNSAFE_PATH`, `SENSITIVE_FILE` or `CONFLICT`. Code `2` indicates invalid usage or incomplete setup such as `NOT_CONFIGURED` or `NEEDS_ROOTS`. Errors go to stderr. Run `mergesync --help` or `mergesync --version` for CLI information.

## Protection settings

From 0.3.0-dev.6, `remote add origin PATH --init` creates a `SIGNED_PLAINTEXT` archive by default. Existing unsigned profiles remain `UNSIGNED_PLAINTEXT`. See [signing and migration](workflows/signed.md) for device setup and explicit unsigned initialization. The [one-way exchange](exchange.md) uses separate state. [Encryption](workflows/encrypted.md) is planned.
