# Insecure workflow with unsigned plaintext

[Overview](../../README.md) · [Installation](../installation.md) · [Settings](../settings.md) · [Permissions](../permissions.md)

**Use trusted storage and disposable data.** Storage readers can read every version and a writer can forge history. Keep a separate backup. Protect both the local state and the exchange. Pause other writers to the working files during each transfer.

These examples target v0.2.0. From 0.3.0-dev.6, use `--init --unsigned` instead of `--init` below only when deliberately creating an unsigned archive. For [signed profiles](signed.md), follow the separate setup and recovery instructions. Switching and reseeding signed targets are unavailable.

## First exchange between two clients

Create the following layout in a new disposable directory. For two computers, put one project on each computer and use the same accessible storage directory. Keep both projects and their private states on local disks.

```text
lab/
  a/
    .syncignore
    notes/
      hello.md
  b/
    .syncignore
    notes/
  exchange/
```

Put the same line `*.tmp` in both policy files with identical bytes. Put `hello from A` in `a/notes/hello.md`. Leave `b/notes` and `exchange` empty. In the following commands, replace `EXCHANGE_PATH` with the absolute path visible to that client. For SMB, use a quoted UNC path such as `"\\server\share\demo-exchange"` on Windows or a mounted path such as `"/mnt/share/demo-exchange"` on Ubuntu. Authenticate through the operating system.

### Client A

Run inside `a`. Only the first client initializes the empty target.

```sh
mergesync init --id demo
mergesync add notes
mergesync remote add origin "EXCHANGE_PATH" --init
mergesync doctor
mergesync push
```

Expect revision 1. Here `origin` names a MergeSync storage directory. Plain `mergesync push` reconciles selected files in both directions. It leaves product Git alone.

### Client B

Run inside `b`. Use the same ID even when checkout names differ.

```sh
mergesync init --id demo
mergesync add notes
mergesync remote add origin "EXCHANGE_PATH"
mergesync pull
```

Check that `notes/hello.md` matches A. Create `notes/answer.md` with the text `hello from B`. Then run the following commands inside `b`.

```sh
mergesync diff
mergesync sync
```

Expect an addition in the diff and revision 2 after sync. Return to `a` and run the following commands.

```sh
mergesync pull
mergesync status
```

Both files should now exist on A. Expect `UP_TO_DATE`, revision 2 and zero pending captures.

## Everyday use

| Command | Behavior |
| --- | --- |
| `mergesync push`, `mergesync push origin`, `mergesync sync` | Reconcile selected files **in both directions**, including deletions. Product Git is untouched. |
| `mergesync pull` | Receive only. Refuses local changes, pending work or a conflict. |
| `mergesync status`, `mergesync diff` | Check progress or list local additions, modifications and deletions since the last applied snapshot. Diff works offline. |
| `mergesync log`, `mergesync history` | List verified target revisions, newest first. |
| `mergesync list`, `mergesync add DIR...`, `mergesync remove DIR...` | Inspect or adjust selected roots before the first capture. Removing a root leaves files on disk. |
| `mergesync remote list`, `mergesync remote test origin`, `mergesync remote remove origin` | Inspect, check the marker or detach the single target. Detaching preserves shared files. |
| `mergesync config list`, `mergesync config get state`, `mergesync config set format json` | Inspect settings, locate private state or set the output default. Override with `--short` or `--json`. |
| `mergesync doctor` | Check Git availability and configured status, including target history and bundle checksums. |

Choose each directory once with `mergesync add`. A new matching file in a nested directory appears automatically. When a regular pull reports `LOCAL_CHANGES`, review `mergesync diff` and use `mergesync sync` to reconcile independent edits. [Understand the effects on Git-tracked files](../settings.md#local-profile) before propagating deletions.

## Search revision history

Upgrade every client before writing a timestamped revision. Keep an independent backup. Development builds from `0.2.0-dev.16` read the original manifests and journals without rewriting older entries. Older clients reject new schema 2 revision manifests. A rollback to old software requires a separate compatible backup.

```sh
mergesync history --last 2 weeks --limit 10
mergesync log --last 3 hours --time-field published_at --local
mergesync history --since 2026-12-15 --until 2026-12-17
mergesync history --since 2026-12-15T08:00:00+01:00 --until 2026-12-18T00:00:00+01:00 --json
mergesync history --revision 3
mergesync history --compare 1 3
```

`captured_at` is the Git time of the source snapshot, in seconds, including offline captures. `published_at` uses the publishing client's clock just before committing the numbered manifest. For a reseed this is when the new lineage is staged. Both clocks are untrusted. Revision numbers determine order. For old entries MergeSync recovers capture time from verified Git bundles in temporary storage. Publication is unknown (`null` in JSON) and excluded from bounded publication queries.

Filters use capture time by default. Dates include the whole UTC day. Exact RFC 3339 instants include the start and exclude the end. `--local` changes list display only. Use `--last` instead of absolute bounds for elapsed minutes, hours, days or weeks up to now. Use positive counts such as `30m`, `3h`, `2d` or `1w`. `--limit` keeps the newest matches.

Use `--revision` to see the file count and paths added, modified or deleted since the previous revision. The first revision starts from an empty selection. `--compare FROM TO` reports changes in the requested direction. Both use a temporary Git repository and leave the working files and journal alone. Use [temporary inspection](#inspect-an-archived-revision) for a separate copy.

## Recover from lost storage

Use 0.1.10 or later on every device. Stop all writers. Keep an independent backup of each client's working files, settings and entire state. If the original is available, [migrate it](#migrate-an-accessible-archive) to preserve history. Otherwise choose a separate empty directory and an established client with a complete local selection.

```powershell
mergesync remote reseed origin "NEW_PATH" --dry-run --json
```

Check the saved source path, destination, applied revision, pending count, changes, file list and hashes against other devices and backups. Every root must contain selected files. The CLI cannot detect all missing files or prove which copy is current. Stop if uncertain. **Only the reviewed live files survive in the new archive.** Remote-only work and earlier revisions are lost there. Pending edits remain in the old state and are never replayed. Keep the token private.

```powershell
mergesync remote reseed origin "NEW_PATH" --dangerous-reseed --expect TOKEN
```

Replace `TOKEN` with the preview's `expect` value. The CLI leaves the old target offline, saves the old binding and journal, and stages an independent snapshot in a new state directory under the old one. Keep the whole directory tree. It verifies a fresh restore of revision 1 and rechecks the selection before replacing the profile. A protected profile can require approval twice. If interrupted, preserve both states and retry only the same command with the same evidence. The retired state keeps `reseed.pending` to block transfers. Never remove this guard to bypass an error.

Quarantine any returning archive. Save peer edits separately. For each peer start a fresh checkout with empty selected roots and fresh state, configure the same project and scope against the new target and run `mergesync pull` through the CLI. Review saved changes manually. A switch, shared restart or force option cannot join histories across the new schema 2 lineage. Restart the MCP server after cutover.

## Migrate an accessible archive

From 0.1.9, stop all writers on all clients, finish pending work and sync the migrating client to the tip. Use an existing empty directory on separate trusted storage. Keep both paths mounted and stable.

```sh
mergesync remote migrate origin "NEW_PATH" --dry-run --json
mergesync remote migrate origin "NEW_PATH" --expect TOKEN
```

Replace `TOKEN` with the preview's `expect` value after checking the project, paths, scope, revision and digest. MergeSync copies committed manifests, bundles and reset records. A shared restart may already have deleted entire generations. Migration cannot recover deleted data. It rejects incomplete retained chains and unsupported protection modes. It imports the bundles into empty repositories and compares the restored tip with the selected paths and bytes before changing the local binding.

On interruption, leave both locations and the local state intact. Repeat the exact confirmation to resume. A matching `migrate.pending` and saved review are required for an incomplete copy. If evidence changes, preserve both sides for reconciliation. Never use an older client to bypass this lock. Protected profiles can prompt before copying and again for the profile update.

Keep the original read-only by operational policy until each peer completes [remote switch](#switch-to-a-copied-archive). The CLI does not change share permissions. If both copies advance, reconcile them before attempting rollback.

## Switch to a copied archive

Available in development builds from 0.1.8. Pause writers on both archives. Keep the original accessible for verification and retries. The destination must already contain a verified copy of the active history on a separate writable path. It may have newer revisions that extend the entire original history. Use trusted storage. Checksums cannot authenticate unsigned data.

From a configured client with at least one applied revision, finish any pending transfers, conflicts, rechecks or interrupted applies. Check that the selected files match the applied snapshot. Run the preview on each client separately.

```sh
mergesync remote switch origin "NEW_PATH" --dry-run --json
```

Review the two absolute paths, project, scope, generation, applied revision, both archive revisions and history digests. The preview reads both archives and checks directory access without writing a probe. Filesystem permissions and free space can still change. Replace `TOKEN` with that client's full `expect` value.

```sh
mergesync remote switch origin "NEW_PATH" --expect TOKEN
mergesync remote list
mergesync status
```

The CLI changes the local binding only. It retains the previous profile and journal in `switch-TOKEN.json` in the private state directory. A [protected profile](../permissions.md) requires OS approval. Review any newer revisions before running `mergesync sync`, which can apply deletions. Restart any running MCP server.

If interrupted with `SWITCH_PENDING`, keep writers paused and repeat the same confirmation with the same path and token. The CLI checks the saved evidence and the current binding before finishing. If the evidence changed, preserve both archives and the client state for review. Never delete the pending record to bypass a refusal. If no switch is pending, repeat the preview after resolving the change.

## Save a local copy

From 0.1.13, choose an approved directory or a subdirectory in a configured project. A remote is optional. Paths are absolute or relative to the project root.

```powershell
mergesync save notes "D:\Backups\notes" --dry-run
mergesync save notes "D:\Backups\notes"
mergesync save notes ./saves/first --once
```

By default the CLI saves once. It copies selected files directly into a new or empty local directory, preserving relative paths and verifying bytes. It honors the project's selection policy, including exclusions. Review the resolved destination and file count with `--dry-run`. Use a private destination on another disk for protection against disk loss. These are plaintext copies. No sync revision is created.

Keep the destination outside selected roots, local state and archive storage. Inside the project or another Git checkout a `.mergesync-save` marker prevents selecting the copy for sync later. Keep that marker intact and review your Git ignore rules separately. MergeSync never edits them.

### Recurring local saves

From 0.1.14, register a rule with `--always`. Registration changes the host profile and prints a rule ID. Preview registration with `--dry-run` first. Replace `ID` below with the returned identifier.

```powershell
mergesync save notes "D:\Backups\notes" --always
mergesync save list
mergesync save test ID
mergesync save run ID
mergesync save remove ID
```

`test` previews a copy. `run` saves immediately. `remove` forgets the rule and preserves all copies. A fixed recurring destination contains timestamped subfolders. For a custom layout, use a template such as `D:\Backups\{year}\notes-{datetime}`. Placeholders expand in UTC to `YYYY`, `YYYY-MM-DD` for `{date}` and `YYYY-MM-DD_HH-MM-SS` for `{datetime}`. A numeric suffix separates simultaneous saves. One-time saves also accept templates and refuse nonempty destinations.

Connect the intended disk before registration. MergeSync checks the identity of the existing parent directory before running a rule. If that directory is replaced, review the disk and register the rule again. Rule settings are local. Upgrade older clients before using a profile with saved rules.

From 0.1.15 a successful ordinary configured sync, pull or push runs registered rules, including transfers through MCP. Registration alone creates no copy. The first transfer establishes a baseline. Later transfers copy only when the selected paths or bytes have changed since the last recorded save. A manual `run` after sync initialization also updates that record. There is no timer or background service. For a project without a remote use `save` or `save run ID`.

Check each rule in the short output or the `saves` array with `--json`. A successful transfer still exits successfully if a local save fails.

| Result | Meaning |
| --- | --- |
| `SAVED` | MergeSync verified a new copy or confirmed a completed copy after an interruption. |
| `UNCHANGED` | The selection matches the last receipt. This does not check whether the disk or old copy is still available. |
| `FAILED` | Review the error and the disk, then repeat `mergesync sync`. The retry uses the latest synchronized contents. It does not backfill intermediate versions. |

Earlier copies survive source edits and deletions. A failed write can leave a partial folder. Keep it separate from verified copies. Local saves are ordinary plaintext directories, independent of the remote revision history used by `restore`. Inspect them directly. Nothing is imported from them automatically.

## Inspect an archived revision

From 0.1.12, run these commands inside a configured project. Use `history` to find revision numbers.

```powershell
mergesync history
mergesync restore --revision 3 --temp
mergesync restore --temp
mergesync restore --revision 3 --to "C:\Temp\Review 3"
```

Each `--temp` call creates a unique folder under the system temporary directory. Omit `--revision` to read the latest committed version. The short output is the absolute folder path. Open it in your file manager, review the files and delete the folder manually when finished. The operating system may clear temporary files. Use `--to` for a location you choose. Its parent must exist and the destination must be new or empty, outside the project, archive and local state. Use a private location for plaintext files.

The CLI reads the configured archive and verifies the selected revision. Local edits and pending transfers stay in place. The copy contains the selected files at their project-relative paths and has no sync relationship with the original. No second profile or `init` is needed. Use `--json` for `path`, `revision`, `commit` and the file count in `files`. A protected profile requires OS approval. These options are CLI-only and cannot be combined with explicit client settings.

## Explicit paths and recovery

For scripting, start with a **separate** disposable layout. This example initializes its own exchange.

Use three separate locations per client. Keep the product directory and its private state directory on local disks. Both clients must see the same dedicated target directory. An existing OS-authenticated SMB session or a mounted path can provide access. Keep passwords out of command lines and project files.

For a local test, create empty directories `a/notes`, `b/notes`, `a-state`, `b-state` and `exchange`. Put the line `*.tmp` in both `a/.syncignore` and `b/.syncignore` using identical bytes. Add a test file under `a/notes`. From their common parent, run the following commands.

```sh
mergesync init --id demo --target exchange --short
mergesync sync --id demo --project a --root notes --state a-state --target exchange --json
mergesync restore --id demo --project b --root notes --state b-state --target exchange --json
```

Edit the file on B, then run the return trip.

```sh
mergesync sync --id demo --project b --root notes --state b-state --target exchange --short
mergesync sync --id demo --project a --root notes --state a-state --target exchange --short
mergesync status --id demo --project a --root notes --state a-state --target exchange --json
```

- Target-only `init --id ID --target DIR` runs once on an existing, empty target from outside a configured checkout. Reuse the same project ID, approved roots, policy and optional rules on every client. A changed scope blocks synchronization. Give each checkout its own initially empty state directory and retain it across restarts.
- `sync` captures the selected files, including deletions, and reconciles in both directions. Keep other writers paused. The client queues local captures for transfer and retry. Rerun `sync` after an outage to replay older captures before newer edits. Keep the complete target history together. Later bundles depend on earlier ones.
- Plain `restore` needs empty selected roots and a fresh client state. Use `--revision 1` to start at an earlier revision. For a disposable copy use [inspection mode](#inspect-an-archived-revision). A restore never rewinds the shared target.
- Only `push --remote origin --branch feature` (with configured or explicit paths) performs a **real Git push** of the named local branch to the same remote branch. Repeat `--branch` for several branches. Use a single named remote with identical fetch and push URLs. The client stages a local snapshot before pushing and queues it only for refs Git reports as updated. A partial push returns an error and identifies backup success or pending work. A failed transfer after a successful push reports `PUSH_SUCCEEDED_BACKUP_PENDING`. Retry with `sync`. Ordinary Git pushes and commits do not invoke MergeSync. A previously unseen remote tip may set `missed_capture` on a later wrapped push. Historical working files cannot be reconstructed from that event.
- Configured `status` reports the software version in JSON, applied revision, remote revision, local changes, pending count and conflict commit. `OFFLINE` means freshness is unknown. If an apply was interrupted, remove the obstruction and rerun `sync`. After `APPLY_RECOVERED`, check the target again for newer updates. File replacement is atomic per file, not across the entire project.
- On `CONFLICT`, inspect the remote version using a separate restore. Review **all** selected files, incorporate the desired changes locally, then use `resolve` with the same arguments as `sync` plus `--reviewed <conflict-commit>` from `status`. This explicitly publishes the entire reviewed selection, including deletions. A changed remote tip requires another review. The original snapshots remain in local Git history.

This prototype loads snapshots into memory and checks the bundle history on the target. Use small projects and stable directories under your control. It does not preserve filesystem permissions, timestamps or empty directories. Do not edit the journal, Git history, bundles or numbered manifests manually.

## Restart and deletion

### Restart one client

A repeated project `mergesync init` returns `ALREADY_CONFIGURED`. Inspect `mergesync config list` first. `mergesync init --force` resets the **local** applied count to zero, keeps unspecified settings and leaves the project, shared history and peers untouched. A plain reset works offline. Unsynced edits on an established client, pending transfers, interrupted applies and unresolved conflicts block the reset. Finish that work first.

The client retains the last verified receipt and common ancestor in the same state directory. On `RECHECK_REQUIRED`, run `mergesync pull` on a clean client or `mergesync sync` to reconcile. The client verifies the earlier history and imports it again from the beginning. An unchanged snapshot consumes no revision. Explicit options on `init --force` replace only the supplied settings. A supplied root list replaces the whole list. Existing history still binds the project ID and scope. A different `--state` selects a fresh empty directory and leaves the old state behind.

If shared history was shortened or replaced without a valid restart record, `DIVERGED_HISTORY` blocks synchronization. Check the target path and recover the verified history from backup.

### Delete shared revisions and start over

**Destructive operation on trusted storage.** Pause writers, check every client's version, review `mergesync status` and make an independent backup first. From an established client at the current revision, `mergesync init --dangerous-reinit` deletes the current shared revision manifests and their referenced bundles. It keeps the target identity, selection, restart records, local Git histories and working files. The active revision becomes zero. A later `mergesync push` on the initiating client publishes its selected files again. Leave it at zero to let other clients adopt an empty selection.

The reset claims the next numbered slot, so a competing publication can block it. A reset record starts a new generation even if the revision number later matches the old one. A stale client, unfinished transfer, unresolved conflict or interrupted apply blocks initiation. An older client without generation support cannot follow the new history. Upgrade all participants before use.

On an established peer, `mergesync status` and ordinary synchronization stop with `REMOTE_REINITIALIZED` and show the new revision and commands. Review the target and replace `TOKEN` with the exact code from that warning. Only one choice is needed.

| Choice | Effect |
| --- | --- |
| `mergesync pull --force --expect TOKEN` | Mirror the new shared selection locally without merging. **Revision zero deletes all selected local files.** Excluded and unrelated files stay in place. |
| `mergesync sync --force --expect TOKEN` | Combine independent paths from both sides. Different bytes at the same path stop with a conflict. |
| `mergesync push --force --expect TOKEN` | Publish the local selection as the next shared revision, including deletions. Earlier revisions of the new generation remain available. No product Git push occurs. |

These choices retire the old pending queue. MergeSync retains the prior journal locally and pins displaced bytes in local Git before applying replacements. If the shared generation or tip changes, run `mergesync status` again and review the new choice. A confirmation code identifies a specific target state and does not authenticate a writer.

The restart is committed before old files are removed. `RESET_COMMITTED_CLEANUP_INCOMPLETE` means the new generation is active but cleanup failed. Inspect the share and backup before proceeding. A disconnected writer can leave orphan uploads. The command does not erase unrelated files, local histories, filesystem snapshots or external backups.

For other protection modes see [signed snapshots](signed.md) and [encrypted snapshots](encrypted.md).
