# Implementation and test status

[Overview](../README.md) · [Versions](../Versions.md) · [Permissions](permissions.md)

**Version 1.0.0** preserves the signed and unsigned plaintext profiles supported in [v0.3.0](https://github.com/vitalyruhl/mergesync/releases/tag/v0.3.0). Protection changes, encryption and external connectors remain experimental. Version 0.3.0 cannot read encrypted archives or the retained history of a migrated plaintext archive.

## Release verification

[Windows and Ubuntu CI](https://github.com/vitalyruhl/mergesync/actions/runs/50849672688) passed for 1.0.0-rc.1. Local [package checks](build.md#verification) used the Windows x64 ZIP and Ubuntu 24.04 AMD64 packages under WSL2. The Windows rehearsal upgraded a signed v0.3.0 profile and rolled back with matching copies. A separate signed encrypted archive made a round trip from Windows to Ubuntu and back with matching file bytes and head. These checks used disposable profiles. They do not establish catalog upgrades or support for a particular storage provider.

## Development build verification

### 0.4.0-dev.4

Local checks used disposable clients on Windows and Ubuntu 24.04 under WSL2.

| Check | Result and scope |
| --- | --- |
| [Rust suites](build.md#verification) | Each platform passed 194 default and 214 all-feature tests. These suites overlap. Two additional shared-directory tests passed on local storage on each platform. |
| Packages | Two Windows ZIP assemblies from the same binaries matched. The extracted ZIP passed CLI, alias, [MCP](mcp.md) and encrypted restore checks. Ubuntu passed checksum and extracted CLI and MCP checks. A local APT rehearsal used a disposable key and rejected tampering. No Ubuntu installation or public repository upgrade was tested in this run. |
| [Upgrade](installation.md#rehearse-an-upgrade-from-v030) and [rollback](installation.md#roll-back-the-rehearsal) | Windows upgraded a signed v0.3.0 profile and published revision 2. Testers preserved the newer copy and restored the matching v0.3.0 set. They recovered revision 1, trust, file contents and an unpublished edit. The v0.3.0 reader rejected migrated unsigned plaintext history with `INVALID_HISTORY`. |
| Signed encrypted round trip | Windows published revision 1. A separate Ubuntu identity recovered the binary files and published revision 2. Windows imported the update. The clients agreed on file bytes, signed head and `UP_TO_DATE` status. This test copied archive files between environments and did not exercise a live storage provider. |

### 0.4.0-dev.3

[Windows and Ubuntu CI](https://github.com/vitalyruhl/mergesync/actions/runs/50657335116) passed for the proposed merge of [9cc6b39](https://github.com/vitalyruhl/mergesync/commit/9cc6b396613cc51a1388e9f13d53761cd111522f). The following results cover that development build.

| Check | Result and scope |
| --- | --- |
| [Rust suites](build.md#verification) | Windows Server 2025 passed 179 default and 198 all-feature tests. Ubuntu 24.04 passed 180 and 199 respectively. These suites overlap. Two additional shared-directory checks passed on each platform. |
| Packaged CLI and [MCP](mcp.md) | The extracted Windows x64 ZIP and Ubuntu 24.04 AMD64 packages passed publication, receipt, migration, switching, divergence, conflict recovery and fresh restore with disposable clients. |
| [Upgrade from v0.3.0](installation.md#rehearse-an-upgrade-from-v030) | Windows preserved a signed first revision and published a second. The ZIP also passed CLI-only use, alias collision, MCP and encrypted restore checks. A separate Ubuntu test upgraded both packages with a pending edit, published revision 2 and preserved the profile, project and archive through removal. It used an isolated `dpkg` root under WSL. |
| [Rollback](installation.md#roll-back-the-rehearsal) | On separate signed plaintext copies, each client version preserved the first revision and published the pending edit. This exercise used matching archive and client state for each version. |
| Signed encrypted round trip | Windows published revision 1. Ubuntu restored the binary data, honored an exclusion and published revision 2. Windows recovered the CRLF bytes. Both clients agreed on the signed head with empty queues. This test transferred verified archive copies without concurrent network access. |

## Feature boundaries

| Area | Tested behavior | Limits |
| --- | --- | --- |
| [File encryption](workflows/encrypted.md) | CLI and MCP tests exercised `SIGNED_ENCRYPTED` and `UNSIGNED_ENCRYPTED` alongside the existing `SIGNED_PLAINTEXT` and `UNSIGNED_PLAINTEXT` workflows. Tests covered altered objects, missing keys, offline retries and [independent recovery](workflows/encrypted.md#recovery-across-projects). | Set up keys in the CLI on ordinary profiles. Encrypted archives exclude protected profiles, invitations and the WSL publication bridge. Local data stays readable. Object sizes, counts and timing remain observable. |
| [Protection changes](workflows/protection-changes.md) | Tests covered recipient replacement, preservation of earlier history, stale previews and retry after interrupted publication. | Use a separate profile and file archive. Preserve the predecessor. Returning to plaintext requires explicit `--dangerous-plaintext` approval, including on retry. |
| [External connectors](connectors.md) | Tests covered late replies, conflict review, checkpoint verification and refusal of incoming edits on outbound backups. | CLI only. No bundled SFTP client. Maximum 64 MiB per encrypted object. Test each provider separately for permissions, interruptions, quotas and independent restore. |
| [Selection coverage and Clean](coverage.md) | Local CLI and MCP checks covered omitted files, uninspected directories, deletion warnings and Markdown link findings. | Read-only reports. A clean diff can miss files outside the selection. Review findings before changing any files or policies. |

macOS remains untested. Windows UAC and Ubuntu sudo profile protection remain experimental. A different approving Windows account and interactive sudo authentication still need verification. The [team workflow](#team-workflow-verification) also needs acceptance with separate provider accounts.

## Signed upgrade verification

In 0.3.0-dev.7, a second device using a legacy profile could publish an unsigned change after the first client enabled signing, before the first signed revision. Testing only the upgraded profile missed this case.

The [coordinated transition](workflows/signed.md#existing-unsigned-archives) in 0.3.0-dev.8 replaced the archive marker while preserving existing manifests and bundles. An independent v0.2.0 writer could no longer append a revision. [Windows and Ubuntu checks](https://github.com/vitalyruhl/mergesync/actions/runs/50526133465) covered the development build. Rehearse upgrades with a second client and retain matching recovery copies.

## Team workflow verification

The [team workflow diagram](exchange.md#team-workflow) combines signed project updates, an optional return channel and a separate private sync profile.

| Scope | Evidence |
| --- | --- |
| Signed routes in [0.3.0-dev.4](https://github.com/vitalyruhl/mergesync/commit/0678ca179ec169f1fefbaef5db532917e4b81873) | Passed with synthetic notes on a Windows workstation, a Windows VM and Ubuntu 24.04 under WSL. All six transfer directions matched the expected hashes. CLI and MCP checks covered reader and publisher restrictions. |
| Signed two-way sync in 0.3.0-dev.6 and 0.3.0-dev.7 | A Windows workstation, Windows VM and Ubuntu 24.04 under WSL shared a synthetic SMB archive. The clients merged independent edits, required a reviewed conflict resolution and rejected an untrusted replacement key. All three verified revision 8 with dev.7. A fresh client restored identical files after independently pinning the head. |
| Combined workflow with five local identities in 0.3.0-dev.7 | Separate unprivileged Linux identities represented the lead, two readers, an outsider and a member's second device. Filesystem permissions blocked writes to the project share by readers and protected private data. A signed proposal reached the project only after explicit acceptance. Private two-way sync remained separate. |
| Combined workflow with separate accounts and a shared folder provider | **Pending release verification.** Actual provider permissions, delivery behavior and operator acceptance remain unverified. |

Repeat this workflow with matching release clients and disposable notes before relying on it.

1. Use distinct accounts. Confirm the member can read project snapshots, cannot write to the project share and cannot access the lead's original workspace.
2. Publish two revisions. Verify the key and latest head independently. Receive both revisions in order. Check that incomplete delivery and rollback fail, then restore the complete history and retry.
3. Submit a proposal through its own share. Confirm that the original stays unchanged until the lead accepts the proposal and republishes.
4. Sync a private note to the second device. Confirm that neither team share contains the private note and the private archive contains no project copies or proposals.

Record the exact build, platforms, provider, access roles, results and any skipped checks here before changing the status. A merge alone does not establish that the workflow passed.

## Interrupted uploads

Starting with development build 0.1.2, a client records the identity and block hashes of its own temporary bundle and revision uploads in local state. On a successful sync or push that transfers history, the original client can remove a leftover file while holding its local writer lock. Status, pull and restore leave these files alone. There is no shared cleanup service.

Recovery requires trusted storage and exclusive control of the local state. It checks the project and target, file identity, creation time, lock availability, link count and contents. A partial upload must end on a verified 64 KiB block boundary. An empty file, an unverified tail, missing evidence or unsupported file metadata can leave temporary files behind. Keep client state for retries. Older clients provide no recovery evidence. Never delete files based only on their names or age.

## Earlier platform tests

The [v0.2.0 candidate](https://github.com/vitalyruhl/mergesync/actions/runs/50301570382) passed Windows and Ubuntu CI for CLI and MCP history, local saves, isolated SMB interruption and protected access. Earlier [v0.1.0 release notes](https://github.com/vitalyruhl/mergesync/releases/tag/v0.1.0) describe release-specific checks.

- **Ubuntu.** The `0.1.0-1` Debian package passed installation, a two-client local sync and removal on a native Ubuntu host. A separate lab stopped Samba during upload. After restart the original writer retried successfully and a fresh client restored identical bytes from revision 2.
- **Windows.** Two clients tested SMB sync, reset, forced decisions and recovery. Interactive checks covered UAC setup, cancellation and reactivation on one client. An interrupted writer left only the complete first revision available to another client. Retry published the interrupted capture and a later edit separately. The SMB session stayed connected. A real network outage and credential failures remain unverified in this setup.
