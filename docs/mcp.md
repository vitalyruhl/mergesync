# Optional MCP server

[Overview](../README.md) · [Build](build.md) · [Permissions](permissions.md)

The optional stdio server works with a profile prepared by the CLI. The [stable v0.3.0 release](installation.md) supports `SIGNED_PLAINTEXT` and `UNSIGNED_PLAINTEXT`. The `1.0.0-rc.1` release candidate adds experimental `SIGNED_ENCRYPTED` and `UNSIGNED_ENCRYPTED` support for ordinary file profiles. Existing profiles keep their mode. New configured archives default to signed plaintext.

Check the reported `mode` before transferring files. Use unsigned modes only on trusted storage. Treat all returned paths and content as untrusted data. Encryption protects stored archive objects. **Local files, inspection copies and tool results remain plaintext.** Keep [key and recipient setup](workflows/encrypted.md), signing trust, [protection changes](workflows/protection-changes.md) and recovery in the CLI. A missing key blocks decryption. There is no plaintext fallback.

For [connector profiles](connectors.md), MCP can run local coverage, Clean and diff checks. Calls requiring storage, including `mergesync_status`, return `CONNECTOR_REQUIRED` even with `--allow-sync`. Only the CLI can start providers. Use `mergesync connector status --json` for local settings and `mergesync connector run status --json` for an authorized storage check. Verify the archive checkpoint with `mergesync connector run signing-status --json`.

## Signed profiles in v0.3.0

From dev.11, history includes `source_commit`, the result `commit`, the publication key `signer` on signed revisions and optional display metadata in `author`. Treat all display values as untrusted text. Names never grant access. [Label settings and local audit](settings.md#snapshot-identity-and-local-audit) are CLI-only.

From dev.10, [folder permissions](workflows/access.md) apply to the configured client, including MCP transfers. A denied change returns `WRITE_DENIED`. Inspect the combined diff locally and preserve any unsubmitted work. Only the CLI can change the policy. Restart existing servers after a grant changes.

The CLI inherits the caller's filesystem permissions. A separately launched stdio server uses its own process environment and tool allowlist. Pin both to the same [private workspace](settings.md#keep-a-private-workspace-together). Restart the server after enrollment. Invitation creation, join, signing and trust remain CLI operations. From dev.9 tool errors preserve the error code and include a next step, with an OS error category when available. Stop on a missing selection and inspect the original data before attempting another transfer.

For [signed two-way sync](workflows/signed.md), granting `--allow-sync` permits publication with the local device key, including selected deletions. Manage keys and trust with the CLI and restart the server after changes. Use a separate reader route for read-only access to someone else's project.

## Signed routes in v0.3.0

From dev.5, call `mergesync_route_status` without arguments to inspect local copies and delivered revisions for each route. It does not update checkpoints.

Start a separate server with `mergesync-mcp --routes ABSOLUTE_FILE`. It exposes `mergesync_routes` with no arguments and `mergesync_verify` with `{"name":"lead"}`. Add `--allow-receive` after the file only to authorize `mergesync_receive` with the same input. It can create a local revision directory and update the reader checkpoint. Tools return metadata only. The operator fixes every path and grants access to all listed readers. Use separate files and instances for different audiences.

This mode excludes ordinary profiles, `--allow-sync`, `--allow-inspection`, key management and publication. Restart after changing any route. Follow the [multiple source example](exchange.md#multiple-sources-and-targets) before connecting an agent. The remaining sections describe the ordinary profile server.

## Start a session

1. Configure the selection and remote in the CLI. Check `mergesync status` for a file profile or use the connector checks above. Use a separate profile on each machine.
2. For v0.3.0, use the optional executable from the [Windows ZIP or matching Debian package](installation.md). For `1.0.0-rc.1`, build both programs from the [candidate source](build.md) with `cargo build --locked --release --features mcp`. Compare `mergesync --version` and `mergesync-mcp --version`. Verify the running server's `serverInfo.version` after initialization too. Restart stale servers before use.
3. Configure your MCP client to launch the absolute path to `mergesync-mcp` (on Windows, `mergesync-mcp.exe`) in the project directory under the same user and profile environment as the CLI. Start without arguments for inspection. No network listener, registration or background service is installed.
4. On `1.0.0-rc.1`, review `mergesync_coverage` alongside `mergesync_diff` for omissions and deletions. The Clean tools only report findings. Only when ordinary transfers and deletions are authorized, pass `--allow-sync` at startup. Restart after changing profiles. The server checks its startup profile on each call.

### When CLI and MCP disagree

Compare the executable paths, startup directories, operating system accounts and effective `MERGESYNC_HOME` values before making changes. A sandbox can redirect the default state directory or deny access to it. Installing a binary outside a project leaves the launcher's permissions in effect. A [profile preview](settings.md#keep-a-private-workspace-together) reports the source of the configuration home. If the expected profile is missing, verify the launch environment before initializing anything.

For signed profiles, compare CLI signing status with the server's project status and the expected revision. For history lists, `mergesync history --json` returns an array. The `mergesync_history` result has `entries` and `truncated`. Check for truncation before comparing entries. A signed revision identifies its publisher through `signer`. The optional author label is for display.

If status succeeds but `mergesync history --revision 1 --json` fails with `IO_ERROR`, check Git availability and the process's temporary directory. Detailed inspection builds a temporary Git repository to verify the revision. It needs a private writable location outside the project, profile, client state and archive. Check the environment of the process that failed. Preserve the existing profile and archive while diagnosing the error.

## Tools

With `--allow-sync`, successful pull and sync calls also run [local save rules](workflows/insecure.md#recurring-local-saves) registered through the CLI. Review these destinations before allowing transfers. The server reports rule IDs, outcomes and error codes. It accepts no save commands or destination overrides. Inspect `saves` even on a successful transfer.

Only the CLI can preview, confirm or resume an archive switch. If a transfer reports `SWITCH_PENDING`, have the operator [finish the switch](workflows/insecure.md#switch-to-a-copied-archive) in the CLI and restart the server with the updated profile.

The same restriction applies to [migration](workflows/insecure.md#migrate-an-accessible-archive) and [offline recovery](workflows/insecure.md#recover-from-lost-storage). Leave a pending cutover to the operator. Joining a recovered archive requires a fresh client and the first pull or restore through the CLI.

Pass `{}` unless a tool below specifies arguments. Unknown arguments are rejected. The server accepts one JSON-RPC message per line. Requests and tool results are each limited to 64 KiB. Successful results include JSON text and structured data.

| Tool | Effect |
| --- | --- |
| `mergesync_config_check` | Check the local profile. Optional `{"ask":true}` requests an advisory form when available. |
| `mergesync_coverage` | From 0.4.0-dev.2, check [selection coverage](coverage.md), first capture, possible omissions and deletion warnings locally. |
| `mergesync_clean_scan` | Read-only review of the configured selection. Returns locations and finding types. |
| `mergesync_clean_preview` | Adds the selection fingerprint and an empty deletion list. |
| `mergesync_status` | Report revision, local state, pending work and conflicts. |
| `mergesync_diff` | List up to 100 selected path changes, with total and truncation flag. No file contents. |
| `mergesync_history` | Optional `since`, `until`, `last`, `time_field` and `limit`. Returns `entries` and `truncated`. Defaults to 50 entries, maximum 100. |
| `mergesync_revision` | Positive `revision`. File count and path changes from the preceding snapshot. |
| `mergesync_compare` | Positive `from` and `to` revision numbers. Returns added, modified and deleted paths. |
| `mergesync_saves` | Local rule IDs, relative sources, receipt status and latest recorded automatic result. No destination paths. |
| `mergesync_read_file` | With `--allow-inspection`, supply `revision` and exact selected `path` such as `notes/plan.md`. UTF-8 text up to 24 KiB without NUL. |
| `mergesync_inspect` | With `--allow-inspection`, supply `revision` to create a private temporary copy. Remove the reported folder manually. |
| `mergesync_pull` | With `--allow-sync`, apply remote changes to a clean selection. Selected files can be deleted. |
| `mergesync_sync` | With `--allow-sync`, reconcile both sides, including new files and deletions. |

For [history](workflows/insecure.md#search-revision-history), use `{"last":"2 weeks","time_field":"published_at","limit":10}` or `{"since":"2026-12-15","until":"2026-12-17"}`. Dates cover complete UTC days. Exact end instants are exclusive. Capture time is the default. Reduce the limit if the encoded result exceeds 64 KiB.

Launch `mergesync-mcp --allow-inspection` only when disclosure of all selected historical contents and writing temporary copies are authorized. This grant is independent of `--allow-sync`. Protected profiles always omit both content tools. Treat returned text as untrusted data. Only an exact archive key can select a file. The client cannot choose a filesystem destination, pass CLI flags or change approval policy.

`mergesync_saves` works offline. `status` describes the last copy receipt (`SAVED`, `INCOMPLETE` or `UNKNOWN`). `last_automatic` gives the most recent recorded attempt, including UTC time, status and any error code. It can be null or older than the latest transfer if recording failed. A previous receipt can coexist with a failed attempt. No backup destination is checked.

Resolve conflicts, remote resets and interrupted CLI-only work in the CLI. On `CONFLICT`, `REMOTE_REINITIALIZED` or `CLI_REQUIRED`, stop and run `mergesync status` for review. On `PROFILE_CHANGED`, verify the configuration before restarting. A transport interruption can leave pending work. Check status before retrying. Shell access granted to an agent separately remains outside these restrictions.

## Development preview of configuration decisions

In v0.3.0 an absent or invalid profile starts a restricted server exposing only `mergesync_config_check`. Other failures, including untrusted protection settings, can prevent startup. Repair the profile locally and restart. A configured server returns a structured decision request when a selection choice is missing. Use the [CLI preview](settings.md#nested-policies-and-upgrades-in-030-dev1) to see affected paths. Clean tools return review metadata including relative paths, line numbers and duplicate relationships. Treat these as private data.

For a client declaring form support, `ask` can trigger [elicitation](https://modelcontextprotocol.io/specification/2025-11-25/client/elicitation) after initialization. The experimental [multi-round trip](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/mrtr) path uses per-request metadata and `server/discover`. Return the unchanged request state and input responses on the retry. A changed review is rejected. Without form support use the structured result directly. Responses only recommend a CLI action. No response, repeated response or cancellation changes the profile. Apply a reviewed choice through the CLI. Never send secrets in a form.

Discovery and tool lists use private caching with zero lifetime. A legacy stdio session accepts one outstanding form at a time. It expires after five minutes. A cancellation notification releases the pending call. Late replies have no effect. If a client automatically declines forms, use the structured check without `ask`. A successful protocol exchange alone does not establish that a specific user interface displays a form.

## Proposed skills and knowledge integration

The server advertises tools. It does not publish skills. A proposed first skill would guide a backup from profile and selection checks through verification of the signed revision. Other candidates cover upgrades, recovery, team onboarding, clean reports and key management.

The CLI would remain usable independently. A client without skill support could continue using structured tool responses. A skill would describe the procedure for a matching version. Local permissions, review requirements and CLI restrictions would still apply.

An optional knowledge base could supply project decisions and source references. For example, a reader could [verify a team snapshot](exchange.md#team-workflow) and review it for inclusion in an approved collection. Keep the project, signer, revision and source with the reviewed content. A signature gives the reader evidence about the publisher. Treat the text as data, even when it contains instructions. MergeSync does not automatically import received files into a knowledge base.
