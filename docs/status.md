# Implementation and test status

[Overview](../README.md) · [Versions](../Versions.md) · [Permissions](permissions.md)

The v0.2.0 development candidate passed [Windows and Ubuntu CI](https://github.com/vitalyruhl/mergesync/actions/runs/50301570382), including CLI and MCP history, local saves, isolated SMB interruption and protected access checks. See [v0.2.0 release notes](https://github.com/vitalyruhl/mergesync/releases/tag/v0.2.0) for release artifacts and upgrade constraints.

The earlier two-client SMB and interactive Windows checks below used development build **0.0.16**. Check [v0.1.0 release notes](https://github.com/vitalyruhl/mergesync/releases/tag/v0.1.0) for the tests run on the release build. Agent tests use synthetic data. HITL means human-in-the-loop acceptance by an operator. A pending or unavailable test leaves that combination unverified.

| Function or platform | Implementation | Agent verification | HITL |
| --- | --- | --- | --- |
| Windows CLI, profiles and file selection | Implemented | Passed locally and on a second Windows client | Existing profile migration and status passed on Windows. File selection pending |
| Git-inspired syntax and optional `ms` alias | Implemented | Windows build, command collision and long form passed | Pending |
| Unsigned two-way sync, restore and merge | Implemented | Two Windows clients on SMB passed | Sync and push passed on a protected client. Restore and merge pending |
| Product Git push, conflicts and retry | Implemented | Disposable Git remotes, reviewed conflicts, locked targets and recovery after process termination passed | Pending |
| Local restart and shared reset | Implemented | Both clients initiated resets. Empty pull preserved excluded data and Git metadata | Passed on the protected client, including cancellation and restart recovery |
| Forced peer decisions | Implemented | Pull, sync and push passed across the two SMB clients. Reused and stale tokens rejected | Peer rejected a stale token and accepted the reviewed pull with UAC off. Protected force operations pending |
| Windows UAC and protected profiles | Experimental | Default off, changed home directory, mismatched paths, forged setting and non-interactive denial tested | Existing profile migration, fresh setup, cancellation, disabling, reactivation and file permissions passed. A different approving account remains untested |
| Ubuntu CLI without sudo | Implemented | Ubuntu 24.04.5 AMD64 VPS passed local APT install, two-client sync and removal | Pending |
| Ubuntu protected profiles with sudo | Experimental | Isolated Ubuntu test passed missing helper, denial, scoped passwordless approval, ACL, normal sync, local reset and disable | Interactive password prompt pending |
| macOS | Portable code may apply. OS approval unsupported | No build or test | No test host available |
| [Optional MCP](mcp.md) | Available in v0.2.0 | Local CLI and stdio tests on Windows and Ubuntu, two Windows clients over SMB on 0.1.3 | Pending |
| [Signed two-way sync](workflows/signed.md) | Experimental | [Three-client lab passed](#team-workflow-verification) | Pending |
| Encryption for ordinary two-way sync | Planned | Pending | Pending |
| Signed Markdown exchange | Experimental | [Three-client lab passed](#team-workflow-verification) | Combined team workflow pending |

## Local v0.3 candidate

The local 0.3.0-dev.12 candidate passed 123 default and 139 all-feature tests on each of Windows x64 and Ubuntu 24.04 under WSL. Both systems also passed the two opt-in local storage tests and the CLI/MCP storage lifecycle including conflict recovery and a fresh restore. On Windows, dev.9 verified a new signed snapshot with optional Git labels and rejected a profile once write limits were enabled. The Windows cleanup regression covers temporary Git repositories after accepted and denied restricted changes.

The combined team workflow remains **experimental**. The [separate provider account checklist](#team-workflow-verification) is still open. Local tests do not establish provider access controls or replace release CI.

## Signed upgrade verification

In dev.7, a second client with its own legacy profile could still publish an unsigned change after the first client enabled signing. The failure occurred before the first signed revision. Testing only the upgraded profile missed this case.

With dev.8, the [coordinated transition](workflows/signed.md#existing-unsigned-archives) replaced the archive marker and preserved the original manifests and bundles. An independent v0.2.0 writer failed before it could append a revision. Tests also covered a stale checkpoint, an interrupted transition, a signed successor and recovery from matched copies. A push without changes left the revision count unchanged.

Windows and Ubuntu 24.04 under WSL each passed 109 default tests, 124 all-feature tests and two additional shared-directory tests. [PR verification](https://github.com/vitalyruhl/mergesync/actions/runs/50526133465) covered Windows Server 2025 and Ubuntu 24.04. These checks cover the development build. Provider-specific team acceptance remains open.

## Team workflow verification

The [team workflow diagram](exchange.md#team-workflow) combines signed project updates, an optional return channel and a separate private sync profile.

| Scope | Evidence |
| --- | --- |
| Signed routes in [0.3.0-dev.4](https://github.com/vitalyruhl/mergesync/commit/0678ca179ec169f1fefbaef5db532917e4b81873) | Passed with synthetic notes on a Windows workstation, a Windows VM and Ubuntu 24.04 under WSL. All six transfer directions matched the expected hashes. CLI and MCP checks covered reader and publisher restrictions. |
| Signed two-way sync in dev.6 and dev.7 | A Windows workstation, Windows VM and Ubuntu 24.04 under WSL shared a synthetic SMB archive. The clients merged independent edits, required a reviewed conflict resolution and rejected an untrusted replacement key. All three verified revision 8 with dev.7. A fresh client restored identical files after independently pinning the head. |
| Combined workflow with five local identities in dev.7 | Separate unprivileged Linux identities represented the lead, two readers, an outsider and a member's second device. Filesystem permissions blocked writes to the project share by readers and protected private data. A signed proposal reached the project only after explicit acceptance. Private two-way sync remained separate. |
| Combined workflow with separate accounts and a shared folder provider | **Pending release verification.** Actual provider permissions, delivery behavior and operator acceptance remain unverified. |

Before publishing this variant as tested on `main`, repeat the workflow with the release candidate and disposable notes.

1. Use distinct accounts. Confirm the member can read project snapshots, cannot write to the project share and cannot access the lead's original workspace.
2. Publish two revisions. Verify the key and latest head independently. Receive both revisions in order. Check that incomplete delivery and rollback fail, then restore the complete history and retry.
3. Submit a proposal through its own share. Confirm that the original stays unchanged until the lead accepts the proposal and republishes.
4. Sync a private note to the second device. Confirm that neither team share contains the private note and the private archive contains no project copies or proposals.

Record the exact build, platforms, provider, access roles, results and any skipped checks here before changing the status. A merge alone does not establish that the workflow passed.

## Interrupted uploads

Starting with development build 0.1.2, a client records the identity and block hashes of its own temporary bundle and revision uploads in local state. On a successful sync or push that transfers history, the original client can remove a leftover file while holding its local writer lock. Status, pull and restore leave these files alone. There is no shared cleanup service.

Recovery requires trusted storage and exclusive control of the local state. It checks the project and target, file identity, creation time, lock availability, link count and contents. A partial upload must end on a verified 64 KiB block boundary. An empty file, an unverified tail, missing evidence or unsupported file metadata can leave temporary files behind. Keep client state for retries. Older clients provide no recovery evidence. Never delete files based only on their names or age.

## Ubuntu package verification

The first local Debian package, `0.1.0-1`, used the v0.1.0 sources. In an isolated Ubuntu environment, 45 regular tests and two additional storage tests passed. An existing `ms` command and manually provisioned helper survived removal. The native VPS ran the installed CLI without elevated privileges. Both disposable clients reached revision 2 on local storage. The host package inventory matched its original state after removal. WireGuard interruption, public repository upgrades and interactive sudo authentication remain open. A separate development test stopped the Samba endpoint during an upload. After restart the original writer retried successfully, and a fresh client restored identical bytes from revision 2.

## Limits of the Windows run

During joint Windows testing, `require_UAC` was enabled only on the VM. The VM published revision 1 after the reset. All 21 files on the receiving PC matched their pre-reset SHA-256 hashes after the forced pull. In an ordinary VM terminal, creating and editing a source file and running `git status` succeeded. Git staging and commits under this configuration remain unverified.

In a separate project, canceling protected initialization left no active profile. After successful setup, canceling deactivation preserved the configuration hash. Approved deactivation created a user profile and left an eight-byte `disabled` marker. Reactivation preserved the new JSON format and restored an administrator-owned configuration with read-only access for the caller.

A separate Windows test stopped the sender after it wrote a temporary SMB upload and before it published the next revision. A second computer restored only the complete first revision. On retry the sender published the interrupted capture as revision 2 and a later edit as revision 3. Restoring revision 2 recovered the earlier edit. The second computer pulled revision 3 and verified the 12 MiB payload by SHA-256. A temporary upload file remained until lab cleanup. The SMB connection stayed active.

On a protected checkout, changing `MERGESYNC_HOME` left protection active. The CLI refused mismatched explicit paths, non-interactive deactivation and a non-interactive forced pull. The protected configuration and its permissions stayed unchanged. A separate disposable checkout passed ordinary Git staging, commit and deletion checks.

The Windows suite passed 45 tests in each build configuration, with and without the optional alias. Two additional tests ran on the SMB target. The two clients and a fresh restore matched four files after a shared restart. A competing reset blocked publication. Review and conflict resolution preserved the outstanding change. Storage tests check competing writers and non-replacing publication. The two-machine run uses an existing authenticated SMB session. An exclusive file lock exercises denial, pending replay and incomplete cleanup. A real network outage, a new credential challenge and authentication denial remain unverified.

For a new platform, record the exact build, OS, filesystem, commands and observed results before changing its status. An implementation alone does not establish support.
