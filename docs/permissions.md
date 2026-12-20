# Permissions and OS approval

[Overview](../README.md) · [Settings](settings.md) · [Restart and deletion](workflows/insecure.md#restart-and-deletion)

**Experimental CLI support.** Interactive Windows tests covered migration, fresh setup, cancellation, disabling protection and reactivation. An isolated Ubuntu test covered denial and a scoped passwordless sudo rule. Approval by a different Windows account and an interactive sudo password prompt remain open. The MCP columns define the maximum permissions. The [optional server](mcp.md) exposes a subset and starts with inspection only. See the [test matrix](status.md) before relying on enforcement.

## Command matrix

The host-local setting `require_UAC` defaults to `false`. Each client enforces its own setting. Enabling it on one computer leaves other clients free to change the shared history under their own local policies. **Allowed** still requires normal filesystem access, caller authorization and all command checks. **Approval** requires the operating system to authorize that operation. **Blocked** means the MCP server must refuse the request, including an equivalent operation under another name.

| Operation | CLI off | MCP off | CLI on | MCP on |
| --- | --- | --- | --- | --- |
| `status`, `diff`, `log`, `history`, `doctor`, `list` | Allowed | Allowed | Allowed | Allowed |
| `config get`, `config list`, `remote list`, `remote test` | Allowed | Allowed | Allowed | Allowed |
| Ordinary configured `push`, `pull`, `sync` | Allowed | Allowed | Allowed | Allowed |
| Automatic local saves within an allowed transfer, using registered rules only | Allowed | Allowed | Allowed | Allowed |
| `init` | Allowed | Allowed | Approval | Blocked |
| Fresh ordinary `init --dry-run` and `join` preview or acceptance (dev.9) | Allowed | Blocked | Blocked | Blocked |
| `invite create` on an ordinary signed profile (dev.9) | Allowed | Blocked | Blocked | Blocked |
| [`access show` and `access set`](workflows/access.md) on an ordinary signed profile (dev.10) | Allowed | Blocked | Blocked | Blocked |
| [`identity` and `audit`](settings.md#snapshot-identity-and-local-audit) on an ordinary profile (dev.11) | Allowed | Blocked | Blocked | Blocked |
| `add`, `remove` | Allowed | Allowed | Approval | Blocked |
| `remote add`, `remote remove` | Allowed | Allowed | Approval | Blocked |
| `remote switch --dry-run` | Allowed | Blocked | Allowed | Blocked |
| `remote switch --expect`, including recovery | Allowed | Blocked | Approval | Blocked |
| `remote migrate --dry-run` | Allowed | Blocked | Allowed | Blocked |
| `remote migrate --expect`, including recovery | Allowed | Blocked | Approval | Blocked |
| `remote reseed --dry-run` | Allowed | Blocked | Allowed | Blocked |
| `remote reseed --dangerous-reseed --expect`, including recovery | Allowed | Blocked | Approval | Blocked |
| `config set` for ordinary settings | Allowed | Allowed | Approval | Blocked |
| `restore` into a fresh client | Allowed | Allowed | Approval | Blocked |
| History details, comparisons and save summaries without destinations | Allowed | Allowed | Allowed | Allowed |
| `restore --temp` and historical file content | Allowed | Only with `--allow-inspection` | Approval | Blocked |
| `restore --to DIR` | Allowed | Blocked | Approval | Blocked |
| `save --dry-run` | Allowed | Blocked | Allowed | Blocked |
| `save` or `save --once` | Allowed | Blocked | Approval | Blocked |
| `save list`, `save test ID` | Allowed | Blocked | Allowed | Blocked |
| `save --always`, `save remove ID`, `save run ID` | Allowed | Blocked | Approval | Blocked |
| `resolve --reviewed` | Allowed | Blocked | Approval | Blocked |
| `init --force` | Allowed | Blocked | Approval | Blocked |
| `init --dangerous-reinit` | Allowed | Blocked | Approval | Blocked |
| `pull`, `sync` or `push` with `--force --expect` | Allowed | Blocked | Approval | Blocked |
| Enable or disable `require_UAC` | Approval | Blocked | Approval | Blocked |

The ordinary `push` row covers MergeSync data only. The optional Git operation with `--remote` and `--branch` can publish product code. The CLI treats that as a separate CLI operation requiring approval when protection is enabled.

Registering a rule authorizes future automatic writes to the selected destination without an additional prompt. Review the CLI preview before approving. Remove the rule to stop future writes.

A normal synchronization can propagate a selected deletion, including deletion of a Git-tracked working file. The approval policy controls exceptional operations. It does not provide a backup or restrict other programs with direct access to the files or share.

## Protected configuration

Install the [matching helper](installation.md#optional-protected-profiles) first. Use an interactive terminal. For a new disposable project use `mergesync init --require-uac --id demo`. For an existing profile choose the applicable command below. Enabling or disabling requires OS authorization.

```sh
mergesync config get require_UAC
mergesync config set require_UAC true
```

Check the effective settings with `mergesync config list`. To opt out, run `mergesync config set require_UAC false`. Use a separate test checkout before any real data.

The approval path works as follows.

1. Display the project and operation and the target when configured. Identify the original caller from its Windows process token or sudo identity. The approving administrator may be a different person.
2. Ask the operating system to authorize a small, administrator-controlled helper. On Windows use UAC. On Ubuntu use the host's sudo policy. Respect the host's configured authentication rules, including authorized passwordless use. A successful authorization does not guarantee that a person saw a new prompt.
3. Give administrators or root control of the protected configuration and its parent directory. Grant the original user read access and the directory access needed to reach it. Keep the writable journal, private history and temporary files separate. Preserve those permissions when replacing the configuration.
4. Keep a protected policy binding so a missing file, a different `MERGESYNC_HOME`, an explicit path or a replacement profile cannot silently turn protection off. Recheck the operation and target before committing any change. Stop on denial, stale approval or an invalid protected profile.
5. Keep Git, hooks, SMB access and project file operations under the original user identity. Require OS approval again to weaken or remove protection.

The protected profile takes precedence over user-writable configuration and is bound to the canonical project location. Moving or cloning a checkout creates a separate location. During migration an older user profile may remain on disk. Disabling protection writes a user profile again. Keep independent backups. Do not mix client versions. File ownership alone is insufficient. Windows can grant deletion through the [parent directory](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-deletefilew), and an [object owner](https://learn.microsoft.com/en-us/windows/win32/secauthz/owner-of-a-new-object) can normally change its permissions. Linux also checks [directory permissions when unlinking files](https://man7.org/linux/man-pages/man2/unlink.2.html).

## Manual acceptance

On a disposable checkout, verify default-off behavior and cancel an enrollment. Confirm the settings remain unchanged. Approve enrollment and check that the original user can read the protected profile but cannot replace or delete it or its parent. Try changing `MERGESYNC_HOME` and using mismatched explicit paths. Confirm normal synchronization preserves the original user's SMB access. Cancel an exceptional action and compare local and shared bytes. Approve a protected change, recheck permissions, then test refusal and approval of disabling protection. Use another clean project to check protected initialization.

Authorization errors include `AUTHORIZATION_REQUIRED` for a non-interactive call, `APPROVAL_HELPER_MISSING` when the expected helper is absent and `AUTHORIZATION_DENIED` for cancellation or helper failure. If protected remote initialization fails after the approved binding was saved, inspect the target and binding before retrying.

## MCP handoff

The server must never request elevation or forward a restart confirmation token. After `REMOTE_REINITIALIZED`, report the reason and revision and refer the operator to `mergesync status` in the CLI. An interrupted CLI-only operation must also finish through the CLI. A regular MCP sync must stop before resuming it. Separate agent shell access requires separate controls.
