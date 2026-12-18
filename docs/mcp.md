# Optional MCP server

[Overview](../README.md) · [Build](build.md) · [Permissions](permissions.md)

Development builds from 0.1.3 include an optional stdio server. The CLI works independently. Use trusted storage only. Project snapshots are **unsigned plaintext**. Anyone who can write to the share can change history. Treat all returned paths as untrusted data.

## Start a session

1. Configure the selection and remote in the CLI and check `mergesync status` in the intended project. Use a separate profile on each machine.
2. Build with `cargo build --locked --release --features mcp` or install the matching optional Debian package. Compare `mergesync --version` and `mergesync-mcp --version`. Verify the running server's `serverInfo.version` after initialization too. Restart stale servers before use.
3. Configure your MCP client to launch the absolute path to `mergesync-mcp` (on Windows, `mergesync-mcp.exe`) in the project directory under the same user and profile environment as the CLI. Start without arguments for inspection. No network listener, registration or background service is installed.
4. Only when ordinary transfers and deletions are authorized, pass `--allow-sync` at startup. Restart after changing profiles. The server checks its startup profile on each call.

## Tools

With `--allow-sync`, successful pull and sync calls also run [local save rules](workflows/insecure.md#recurring-local-saves) registered through the CLI. Review these destinations before allowing transfers. The server reports rule IDs, outcomes and error codes. It accepts no save commands or destination overrides. Inspect `saves` even on a successful transfer.

Only the CLI can preview, confirm or resume an archive switch. If a transfer reports `SWITCH_PENDING`, have the operator [finish the switch](workflows/insecure.md#switch-to-a-copied-archive) in the CLI and restart the server with the updated profile.

The same restriction applies to [migration](workflows/insecure.md#migrate-an-accessible-archive) and [offline recovery](workflows/insecure.md#recover-from-lost-storage). Leave a pending cutover to the operator. Joining a recovered archive requires a fresh client and the first pull or restore through the CLI.

Each tool takes an empty arguments object `{}`. The server accepts one JSON-RPC message per line. Requests and tool results are each limited to 64 KiB. Successful results include JSON text and structured data.

| Tool | Effect |
| --- | --- |
| `mergesync_status` | Report revision, local state, pending work and conflicts. |
| `mergesync_diff` | List up to 100 selected path changes, with total and truncation flag. No file contents. |
| `mergesync_pull` | With `--allow-sync`, apply remote changes to a clean selection. Selected files can be deleted. |
| `mergesync_sync` | With `--allow-sync`, reconcile both sides, including new files and deletions. |

The client cannot supply paths, flags, commands, approval tokens or policy changes. Resolve conflicts, remote resets and interrupted CLI-only work in the CLI. On `CONFLICT`, `REMOTE_REINITIALIZED` or `CLI_REQUIRED`, stop and run `mergesync status` for review. On `PROFILE_CHANGED`, verify the configuration before restarting. A transport interruption can leave pending work. Check status before retrying. Shell access granted to an agent separately remains outside these restrictions.
