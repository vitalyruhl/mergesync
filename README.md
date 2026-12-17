# MergeSync

## Why MergeSync exists

You push your code, switch computers and discover that your working notes and AI assistant memories stayed behind. MergeSync gives selected folders their own revision history on a shared drive. Sync on demand, even if the other computer is offline.

- **Share project memories with your team.** Sync decisions, open tasks and troubleshooting notes so teammates and their AI assistants can pick up where you left off. Keep personal notes outside the shared selection.
- **Merge edits.** A normal sync combines independent edits to the same file. If changes conflict, MergeSync preserves both versions for review.
- **Recover earlier work.** Use [`mergesync restore`](docs/workflows/insecure.md#explicit-paths-and-recovery) to recover the latest files or inspect an earlier revision in a separate folder. The shared history stays intact.
- **Let AI agents handle routine sync (planned for v0.1.x).** The optional Model Context Protocol (MCP) server will let an agent check for changes, pull shared memories and publish updates directly from your AI client. Conflict resolution, forced changes and history resets will [stay in the CLI](docs/permissions.md#command-matrix).

[Syncthing](https://docs.syncthing.net/intro/getting-started.html) pairs devices to synchronize folders. [MemSync](https://github.com/gossipcat-ai/memsync/tree/6b21e1c6976057704fcc4db672e7f1d7a9c8b9fd) stores coding agent memory in a GitHub Gist. MergeSync uses a directory both computers can access, such as an SMB share on a NAS.

The current CLI stores unsigned plaintext on trusted storage. The [roadmap](Versions.md) includes **digital signatures for v0.2.0** and **optional encryption for v0.3.0**.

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

Tested an SMB share on a NAS. OneDrive and VPS storage are unverified examples and require a compatible shared folder.

## Getting started

**Development build · Windows x64 tested.** Use a trusted share and keep an independent backup. Anyone who can read the share can read the snapshots. Anyone who can write to it can forge history. Checksums help detect corruption.

The primary command is `mergesync`. Its syntax is inspired by Git. `ms` is an optional alias. If another program or shell alias already uses `ms`, leave it unchanged and use `mergesync` throughout. See the [function and test matrix](docs/status.md) for what has been verified.

| Start here | What you will find |
| --- | --- |
| [Installation](docs/installation.md) | Check prerequisites, run the CLI and verify the version. |
| [First sync](docs/workflows/insecure.md#first-exchange-between-two-clients) | Send notes to a second computer and bring an edit back. |
| [Build and test](docs/build.md) | Build both CLI names from source and run the test suites. |
| [Settings](docs/settings.md) | Choose directories, preview filters and locate the local profile. |
| [Permissions](docs/permissions.md) | Check the CLI permission matrix, experimental OS approval and planned MCP restrictions. |

## Workflows

| Mode | Protection | Availability |
| --- | --- | --- |
| [Insecure](docs/workflows/insecure.md) | Unsigned plaintext on trusted storage | Available in the development CLI |
| [Signed](docs/workflows/signed.md) | Verify the sender and integrity of readable snapshots | Planned for v0.2.0 |
| [Encrypted](docs/workflows/encrypted.md) | Limit access to authorized recipients, with optional signing | Planned for v0.3.0 |

## Contribution policy

Open an issue before starting a feature, a substantial refactor, a breaking change or work affecting permissions, storage or deletion. Small documentation fixes, test improvements and focused bug fixes with a reproduction can go straight to a pull request.

Target `dev-v0.1.x`. For behavior changes and bug fixes, write a failing test first and include both the failing and passing results. A maintainer must approve the final revision and all applicable checks must pass before merge.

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
