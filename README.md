<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/wordmark-dark.svg">
    <img alt="MergeSync" width="420" src="docs/assets/wordmark-light.svg">
  </picture>
</h1>

MergeSync is an open-source Rust CLI for syncing AI agent memories, project plans and Git-ignored files across computers. It uses a shared folder, three-way merges and a separate revision history. You need Git and trusted storage, but no dedicated sync server or cloud account.

**[Download v0.3.0](https://github.com/vitalyruhl/mergesync/releases/tag/v0.3.0) · Windows x64 · Ubuntu 24.04 AMD64 · Signed and unsigned plaintext**

[First sync](docs/workflows/signed.md#start-a-new-archive) · [Test status](docs/status.md) · [Roadmap](Versions.md) · [Guide for AI agents](llms.txt)

**Upgrading an existing profile?** [Back up and upgrade all clients together](docs/installation.md#upgrade-to-v030). Existing unsigned archives stay unsigned until you explicitly enable signing.

## Testing the signed exchange

Version 0.3.0 adds [folder permissions](docs/workflows/access.md) and [optional Git author labels](docs/settings.md#snapshot-identity-and-local-audit). Publisher trust follows the verified key. The combined team workflow remains experimental pending acceptance with separate provider accounts.

See [how a team can receive project notes while keeping personal notes private](docs/exchange.md#team-workflow) and [what has been tested](docs/status.md#team-workflow-verification).

This release includes [signed Markdown exchange](docs/exchange.md) and [multiple independent routes](docs/exchange.md#multiple-sources-and-targets) in the CLI and optional MCP server. Start with a synthetic rehearsal. Use a separate private source, a dedicated transfer folder and an independently confirmed publisher key and starting snapshot. The exchange is signed plaintext. For two-way editing, try a separate [signed profile](docs/workflows/signed.md). Installing the CLI cannot change existing sharing permissions.

## Why MergeSync exists

You push your code, switch computers and discover that the notes explaining your last decision stayed behind. MergeSync lets you share those notes without adding them to the project's Git history. When two people edit the same document, a normal sync combines independent changes and preserves conflicting versions for review.

[Syncthing](https://docs.syncthing.net/intro/getting-started.html) pairs devices to synchronize folders. [MemSync](https://github.com/gossipcat-ai/memsync/tree/6b21e1c6976057704fcc4db672e7f1d7a9c8b9fd) stores coding agent memory in a GitHub Gist. MergeSync uses a directory both computers can access, such as an SMB share on a NAS.

## Is MergeSync right for you?

- **Move between a workstation, laptop and VM.** Sync selected folders such as `.Plan` or Serena's `.serena/memories`. New files in those folders are included automatically unless excluded.
- **Share project knowledge with a team.** Give teammates and their AI assistants the same decisions, open tasks and troubleshooting notes. Keep personal files out of the selection with [`.syncignore`](docs/settings.md).
- **Work offline.** If the share is unavailable when you sync, MergeSync queues the changes locally. Run `mergesync sync` again after reconnecting.
- **Keep local copies.** [Save a folder](docs/workflows/insecure.md#save-a-local-copy) once without a remote or register a rule to save changes after sync. [Inspect an archived revision](docs/workflows/insecure.md#inspect-an-archived-revision) in a temporary directory.
- **Find changes by time.** Use [`mergesync history --last 2 weeks`](docs/workflows/insecure.md#search-revision-history) to find captures, then compare revisions. Upgrade all participants before the first timestamped write.
- **Recover earlier work.** Use [`mergesync restore`](docs/workflows/insecure.md#explicit-paths-and-recovery) to set up a new computer. From 0.1.12, [`mergesync restore --temp --revision 3`](docs/workflows/insecure.md#inspect-an-archived-revision) lets you inspect a separate copy without changing the active client or shared history.

The optional [Model Context Protocol (MCP) server](docs/mcp.md) lets an AI agent inspect changes. Operators can enable ordinary pull and sync at startup. Conflict resolution, forced changes and history resets [stay in the CLI](docs/permissions.md#command-matrix).

## How sync works

Start a plan on your desktop, update it on your laptop and bring the changes back. The two computers can be online at different times.

```mermaid
sequenceDiagram
    participant A as Desktop
    participant S as Shared folder<br/>(NAS / OneDrive / VPS)
    participant B as Laptop
    Note over A: Write the plan
    A->>S: mergesync push (revision 1)
    B->>S: mergesync pull
    S-->>B: Revision 1
    Note over B: Update the plan
    alt Shared folder available
        B->>S: mergesync sync (revision 2)
    else Shared folder offline
        B--xS: mergesync sync
        Note over B: MergeSync queues the edit locally
        B->>S: Retry mergesync sync after reconnecting
    end
    A->>S: mergesync pull
    S-->>A: Revision 2 with the updated plan
```

## Capabilities and limitations

| Area | Current support |
| --- | --- |
| File selection | Git-ignored, untracked and tracked files in selected folders. |
| Synchronization | On demand via CLI or scripts. Offline retry, three-way text merge, conflict detection and revision recovery. |
| AI agent memory | File-based sharing works today. An optional [MCP server](docs/mcp.md) supports inspection and authorized transfers. |
| Storage | Tested over SMB on a NAS. OneDrive and VPS storage are unverified examples that require a compatible shared folder. No native cloud connectors. |
| Platforms | Windows x64 and Ubuntu 24.04 AMD64 tested. SMB checks include Windows clients and a Linux container lab. macOS is untested. |
| Protection | New configured archives default to signed plaintext. Unsigned mode remains available. The development build adds optional encryption for new archives. |

**Use a trusted share and keep an independent backup.** Readers can see every snapshot, and writers can corrupt storage or forge unsigned history. Sync can propagate deletions, including those of Git-tracked files. MergeSync is designed for small project folders and runs only when invoked.

## Getting started

The primary command is `mergesync`. Its syntax is inspired by Git. `ms` is an optional alias. If another program or shell alias already uses `ms`, leave it unchanged and use `mergesync` throughout.

| Start here | What you will find |
| --- | --- |
| [Installation](docs/installation.md) | Check prerequisites, run the CLI and verify the version. |
| [First sync](docs/workflows/signed.md#start-a-new-archive) | Send notes to a second computer and bring an edit back. |
| [Build and test](docs/build.md) | Build both CLI names from source and run the test suites. |
| [Settings](docs/settings.md) | Choose directories, preview filters and locate the local profile. |
| [Permissions](docs/permissions.md) | Check the CLI permission matrix, experimental OS approval and MCP restrictions. |

## Workflows

Use the [unsigned plaintext workflow](docs/workflows/insecure.md) only on trusted storage. Follow the [signed workflow](docs/workflows/signed.md) for new configured archives. Test the [encrypted workflow](docs/workflows/encrypted.md) with synthetic data on 0.4.0-dev.3. Review [selection coverage](docs/coverage.md), [changing recipients](docs/workflows/protection-changes.md) and [external connectors](docs/connectors.md) before a rehearsal. The released v0.3.0 client cannot use encrypted archives.

## Contribution policy

Open an issue before starting a feature, a substantial refactor, a breaking change or work affecting permissions, storage or deletion. Small documentation fixes, test improvements and focused bug fixes with a reproduction can go straight to a pull request.

Open pull requests against `main`. A maintainer may change the target to the appropriate development branch before review. Accepted contributions ship in a future release.

For behavior changes and bug fixes, write a failing test first and include both the failing and passing results. A maintainer must review and approve the final revision. All applicable checks must pass before integration.

[Contribution guide](contribution.md) · [Pull request checklist](.github/CONTRIBUTING.md)

MergeSync is developed with AI assistance.

## Version History

See [Versions.md](Versions.md) for release highlights and the roadmap.

## ToDo / Issues

- [Bugs and feature requests](https://github.com/vitalyruhl/mergesync/issues)
- [Implementation and test status](docs/status.md)

## Donate

<table align="center" width="100%">
  <tr>
    <td align="center" width="50%">Make a one-time donation</td>
    <td align="center" width="50%">Support ongoing development</td>
  </tr>
  <tr>
    <td align="center">
      <a href="https://paypal.me/FamilieRuhl"><img src="https://www.paypalobjects.com/en_US/i/btn/btn_donateCC_LG.gif" alt="Donate via PayPal"></a>
    </td>
    <td align="center">
      <a href="https://www.patreon.com/join/6555448/checkout"><img src="https://c5.patreon.com/external/logo/become_a_patron_button.png" alt="Become a patron on Patreon" width="200"></a>
    </td>
  </tr>
</table>

---

## Copyright

Copyright © 2026 Vitaly Ruhl

Licensed under the [GNU General Public License v3.0 only](LICENSE) (`GPL-3.0-only`).
