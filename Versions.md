# Versions

[Overview](README.md) · [Development and review rules](contribution.md)

This history groups related development builds. A version identifies the code under test. Release milestones are listed separately.

## 1.0.0-rc.1

This first release candidate for 1.0.0 includes the changes from the 0.4.0 development series below. The [published 0.3.0 packages](https://github.com/vitalyruhl/mergesync/releases/tag/v0.3.0) use plaintext archives. To test the candidate, [build the branch](docs/build.md) and check the version of every participating client. Start with disposable profiles and an empty destination.

- **Existing users** can keep their current archive format. Check [coverage](docs/coverage.md) before relying on a backup. A clean sync can still omit files outside the selection.
- **New encrypted archives** can use independent keys for each device and a separate [offline recovery recipient](docs/workflows/encrypted.md#restore-from-a-saved-identity-file). Verify publisher identity separately. Keep the old archive and matching client state until a fresh reader has recovered the intended history.
- **External storage** requires a trusted local [connector](docs/connectors.md) for each required role. The packages include no SFTP provider. Keep outbound backups separate from shared destinations.

## 0.4.0-dev.4 (unreleased)

- Check selected files for private age identities. Keep all private key material outside the selection.
- Preserve the verified checkpoint during [protection changes](docs/workflows/protection-changes.md) and recovery. Use the configured profile for diagnostics and access previews.
- Check outbound backup history and encrypted object sizes. Review the [connector recovery steps](docs/connectors.md#failure-and-recovery) for interrupted transfers and shared restarts.
- Check a restricted writer's reviewed resolution against the remote version, including changes to read-only files.

## 0.4.0-dev.3 (unreleased)

- Check the migrated history against its verified checkpoint and recheck the selected signing identity before completing a protection change.
- Recheck the profile, selection and captured bytes after interrupted connector operations. Reconcile a lost acknowledgement before applying a reviewed resolution.
- Verify the signing checkpoint over the configured connection with `connector run signing-status`. Document [shared and project-specific recovery recipients](docs/workflows/encrypted.md#recovery-across-projects).
- Build Windows and Debian review packages with the same offline dependency notice checks. Rehearse a Windows upgrade using a disposable signed profile.

## 0.4.0-dev.2 (unreleased)

- [Change recipients or migrate history](docs/workflows/protection-changes.md) into a separate archive after checking the preview. Keep the original archive. Returning to plaintext requires an extra confirmation.
- Use [CLI connectors](docs/connectors.md) to request a connection, transfer signed encrypted objects, verify storage and release the job's use of the connection. Shared work and outbound backups use separate destinations.
- Check [selection coverage](docs/coverage.md) with the CLI or MCP. Clean distinguishes missing, excluded and unverifiable links and highlights potential deletions. The reports are read-only.
- Incomplete key setup blocks plaintext initialization even after loss of the key directory. A missing identity also blocks offline transfers. Verify preserved publisher statements during history reads.

## 0.4.0-dev.1 (unreleased)

[Optional archive encryption](docs/workflows/encrypted.md) for fresh ordinary profiles covers the marker, revision manifests and bundles. Each device can have its own recipient key. Include an independent recovery recipient before the first transfer. Signing remains independent. CLI and MCP report the configured mode. Existing archives and the signed exchange retain their current format. Migration, recipient changes and external connection providers remain under development.

## [v0.3.0](https://github.com/vitalyruhl/mergesync/releases/tag/v0.3.0)

New configured archives default to signed plaintext. Existing unsigned archives retain their mode. Follow the [upgrade guide](docs/installation.md#upgrade-to-v030) before enabling signing or restricting writers. Signing authenticates publication by a trusted key. It leaves snapshots readable. Team exchange remains experimental pending verification with separate provider accounts.

### 0.3.0-dev.13

A missing or inaccessible publisher key now carries a `signing_key` diagnostic with recovery guidance. The underlying error code is preserved. The client never generates a replacement key on retry.

### 0.3.0-dev.12

Windows clients now clear read-only flags on single-link Git pack files in disposable repositories before cleanup. Tests cover both accepted and rejected updates from a restricted peer.

### 0.3.0-dev.11

The [snapshot identity](docs/settings.md#snapshot-identity-and-local-audit) settings add optional display labels to future Git commits. CLI and MCP history distinguish these labels from the verified publisher key and show the source and result commits. The archive format is unchanged. The local CLI audit records label, trust and access changes. Team workflows remain experimental.

### 0.3.0-dev.10

Signed profiles can limit a device to reading the archive or exchanging changes under specific directories and exact file names. Clients review a local policy change against the verified head, check changes before capture and validate incoming revisions before applying them. See [folder permissions](docs/workflows/access.md).

### 0.3.0-dev.9

Fresh ordinary initialization can preview and create missing selected directories. CLI and MCP errors include recovery guidance. Signed clients can export public enrollment metadata and preview a verified restore before accepting an invitation. Existing client homes, trust and archive formats remain unchanged.

### 0.3.0-dev.8

Converting an existing archive to signed mode now replaces its marker before reporting success. This prevents a second legacy client from publishing before the first signed change. Earlier snapshots remain unsigned. See [transition and recovery](docs/workflows/signed.md#existing-unsigned-archives). Exchange operations now explicitly release their file lock when they finish.

### 0.3.0-dev.7

Corrected CLI help and MCP descriptions for signed and unsigned profiles. Signed history now includes the public key in `signer`. No archive format change from dev.6.

### 0.3.0-dev.6

Added experimental [signed two-way synchronization](docs/workflows/signed.md). New configured archives use Ed25519 signatures by default. Existing profiles keep their current behavior. A coordinated transition can preserve a verified unsigned prefix. Each device manages its own signing key and approved peers. Storage remains plaintext.

### 0.3.0-dev.5

Starting the CLI without arguments displays the version and first steps and exits successfully. Invalid commands still fail. Added read-only [route status](docs/exchange.md#multiple-sources-and-targets) to CLI and MCP.

### 0.3.0-dev.4

Added [named routes](docs/exchange.md#multiple-sources-and-targets) for multiple signed sources and destinations. Read-only MCP verification and optional local receipt use fixed operator configuration. The CLI retains trust and publication. Ordinary profiles stay separate.

### 0.3.0-dev.3

Added an experimental [signed exchange](docs/exchange.md) for a single publisher and independently pinned readers. Explicit Markdown selection, review before signing, verified revision history and fresh local copies keep the original workspace separate. Transfer files contain plaintext. Existing synchronization profiles and MCP tools retain their original behavior.

### 0.3.0-dev.2

Added an [opt-in Windows publisher for WSL](docs/settings.md#publishing-from-wsl-to-an-existing-smb-archive) for existing SMB archives. A client with a pending change can retry without resetting its local history. The helper requires an exact target, a trusted Windows CLI hash and matching versions. Improved MCP discovery compatibility, legacy form cancellation and timeout handling.

### 0.3.0-dev.1

Opt-in [nested policy recovery](docs/settings.md#nested-policies-and-upgrades-in-030-dev1), local configuration diagnostics and [read-only clean reports](docs/settings.md#reviewing-selected-notes). The optional [MCP preview](docs/mcp.md#development-preview-of-configuration-decisions) adds advisory forms and a structured fallback. Existing selections stay unchanged until explicitly upgraded. New selection histories and schema 2 local profiles require compatible clients. Storage is still unsigned plaintext.

## [v0.2.0](https://github.com/vitalyruhl/mergesync/releases/tag/v0.2.0)

This release adds optional MCP tools, timestamped history, one-way local saves, archive migration and recovery, and cleanup of interrupted uploads. Windows x64 and Ubuntu 24.04 AMD64 packages support CLI-only use. Follow the [upgrade guide](docs/installation.md#upgrade-to-v020) before the first sync. Storage remains unsigned plaintext.

### v0.2.0-dev.16–17

[Search history](docs/workflows/insecure.md#search-revision-history) by capture or publication time, compare revisions and inspect save outcomes through [MCP](docs/mcp.md). Historical file reads and temporary copies require separate authorization. Update all clients before writing new manifests. The new reader accepts old archives and journals. Earlier readers reject timestamped revisions.

### v0.1.15

Run registered [local saves](docs/workflows/insecure.md#recurring-local-saves) after a successful sync. Report each result independently and retry missed copies on the next sync.

### v0.1.14

Register and manage [recurring local saves](docs/workflows/insecure.md#recurring-local-saves). Preview timestamped destinations or run a rule manually.

### v0.1.13

[Save a local copy](docs/workflows/insecure.md#save-a-local-copy) of an approved folder with the CLI, including while the remote is offline.

### v0.1.12

[Inspect an archived revision](docs/workflows/insecure.md#inspect-an-archived-revision) with `restore --temp` or `restore --to DIR`. Both accept `--revision N` and leave the active client unchanged.

### v0.1.11

Automated [storage tests](https://github.com/vitalyruhl/mergesync/blob/9cc6b396613cc51a1388e9f13d53761cd111522f/tests/storage/README.md) exercise the CLI and MCP with independent clients. The Linux runner also tests migration interruption, protected switching and recovery over SMB.

### v0.1.10

The CLI can [recover from lost storage](docs/workflows/insecure.md#recover-from-lost-storage) using reviewed local files. The new archive starts at revision 1. All peers need fresh state and a client that supports the new lineage marker.

### v0.1.9

The CLI can [migrate an accessible archive](docs/workflows/insecure.md#migrate-an-accessible-archive) to empty storage, verify a fresh restore and move the local binding. Other clients switch separately.

### v0.1.8

The CLI can [switch a clean client to a verified copy](docs/workflows/insecure.md#switch-to-a-copied-archive) of its archive. Preview the change and confirm it with the returned token. The client's applied revision and selected files stay unchanged until the next transfer.

### v0.1.5–v0.1.7

The manual [APT archive workflow](https://github.com/vitalyruhl/mergesync/blob/9cc6b396613cc51a1388e9f13d53761cd111522f/packaging/debian/README.md#archive-signing) separates package builds, index checks and approval for signing. Before signing, the runner verifies that the reconstructed Release file matches the digest shown for review. The workflow has no publication permissions. Project snapshots remain unsigned plaintext.

### v0.1.4

MCP now reports the new revision after a remote restart. The operator must review the restart in the CLI. The confirmation token stays out of MCP responses.

### v0.1.3

The optional [MCP server](docs/mcp.md) provides status and diff over stdio. Launch with `--allow-sync` to enable ordinary pull and sync. The Debian build can produce a separate server package that requires the exact CLI version. The local APT test repository uses a disposable key. Project snapshots remain unsigned plaintext.

### v0.1.2

After a successful sync, the original writer can recover a verified temporary upload left by an interrupted publication. Files from older versions and uncertain matches stay untouched. See [upload recovery](docs/status.md#interrupted-uploads).

### v0.1.1

Added light and dark logos to the README. Windows builds now include the MergeSync icon, version and a distinct file description for each executable.

## [v0.1.0](https://github.com/vitalyruhl/mergesync/releases/tag/v0.1.0)

First standalone CLI release for Windows x64 and Ubuntu 24.04 AMD64. Sync selected files through a trusted shared folder, merge independent changes and restore earlier revisions. Storage is unsigned plaintext. The Windows ZIP and the Ubuntu package include the corresponding optional approval helper. See the [installation guide](docs/installation.md) before enabling it.

## Development history

| Versions | Main changes |
| --- | --- |
| v0.0.1 | Initial read-only CLI with scoped file discovery, filtering and fingerprints. |
| v0.0.2–v0.0.6 | Unsigned plaintext synchronization, restore, conflict handling and retry. Two Windows clients exercised SMB transfers with v0.0.6 after a concurrent publication fix. |
| v0.0.7–v0.0.10 | Short `ms` commands, project discovery, local profiles, remote management, status and history. Added local restart with revalidation. |
| v0.0.11–v0.0.14 | Shared history restart and explicit peer decisions. Tested deletion boundaries and Git overlap. Fixed a Windows path collision with an excluded directory. |
| v0.0.15–v0.0.16 | Added experimental OS approval for protected profiles, made the `ms` alias optional and tested the `mergesync` workflow with two Windows clients over SMB. |

See the [implementation and test matrix](docs/status.md) for platform evidence and outstanding operator checks.

## Planned releases

The CLI is a standalone product. Its first release covers synchronization, conflict handling and recovery on trusted storage. MCP, signing and encryption extend that workflow in later releases.

| Milestone | Target |
| --- | --- |
| After v0.1.0 | WinGet submission and catalog installation tests on two computers. Local APT installation tested on Ubuntu 24.04 AMD64. Ubuntu network interruption testing remains open. |
| v0.2.0 | Add upload recovery, storage changes, local saves, timestamped history and optional MCP inspection. Verify CLI and MCP interoperability on SMB and test WinGet and APT upgrades from v0.1.x. Keep CLI-only installations available. |
| v0.3.0 | Digital signatures and publisher verification. Keep unsigned operation available on trusted storage. |
| 0.4.0 development builds | Optional encryption with independent signing and recovery. |
| v1.0.0-rc.1 | Test the Windows portable ZIP and Ubuntu packages, upgrade, recovery, rollback and cross-platform interoperability. |
| v1.0.0 | Publish the verified CLI and optional MCP packages after acceptance. Keep CLI-only installation and upgrades available. |
| Future Windows installer | Support user and machine scope, a choice of installation directory and optional components. |

Add a new group when a meaningful capability or compatibility change lands. Keep routine fixes within the relevant range. Record release dates only after publication.
