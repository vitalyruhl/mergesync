# MergeSync

MergeSync keeps selected project files in sync across computers through a shared directory. Use it for working notes, plans or other files that have their own history outside your project's Git commits. One selection covers new files in nested folders. Synchronization runs on demand.

The primary command is `mergesync`. Its syntax is inspired by Git. `ms` is an optional alias. If another program or shell alias already uses `ms`, leave it unchanged and use `mergesync` throughout. See the [function and test matrix](docs/status.md) for what has been verified.

**Development build.** The CLI currently transfers **unsigned plaintext**. Anyone with read access to storage can read the snapshots. A writer can forge history. Checksums help detect corruption. Test with disposable data on trusted storage and keep an independent backup.

## Guides

| Start here | What you will find |
| --- | --- |
| [Installation](docs/installation.md) | Run a local executable on Windows or Ubuntu and verify the version. |
| [Build and test](docs/build.md) | Build both CLI names from source and run the test suites. |
| [Settings](docs/settings.md) | Choose directories, preview filters and locate the local profile. |
| [Permissions](docs/permissions.md) | Check the CLI permission matrix, experimental OS approval and planned MCP restrictions. |

## Workflows

| Mode | Protection | Availability |
| --- | --- | --- |
| [Insecure](docs/workflows/insecure.md) | Unsigned plaintext on trusted storage | Available in the development CLI |
| [Signed](docs/workflows/signed.md) | Verify the sender and integrity of readable snapshots | Planned for v0.2.0 |
| [Encrypted](docs/workflows/encrypted.md) | Limit access to authorized recipients, with optional signing | Planned for v0.3.0 |

See [version history and roadmap](Versions.md) for milestones, including the planned MCP server. Read [how to contribute](contribution.md) before proposing a change.

**AI-assisted development.** The project owner sets the goals and makes release decisions. AI assistance is used to write code, design tests and prepare documentation.

## License

MergeSync is licensed under [GNU GPL version 3 only](LICENSE) (`GPL-3.0-only`).
