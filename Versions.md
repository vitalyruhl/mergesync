# Versions

[Overview](README.md) · [Development and review rules](contribution.md)

This history groups related development builds. A version identifies the code under test. Release milestones are listed separately.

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
| v0.1.0 | Standalone CLI for unsigned plaintext on trusted storage already accessible to the user. Publish setup guidance, verified platforms, limitations and the roadmap. |
| After v0.1.0 | Attempt WinGet distribution and test the installed Windows package on two computers. Test an APT installation on Ubuntu before MCP development. |
| v0.1.x | Develop the optional MCP server after the Ubuntu test. Verify CLI and MCP interoperability on SMB. Keep a CLI-only installation available. |
| v0.2.0 | First add safe cleanup of abandoned temporary uploads, then signing and publisher verification. Test upgrades from v0.1.x via WinGet and APT. |
| v0.3.0 | Optional encryption with independent signing and recovery. |
| v1.0.0-rc.1 | Remaining commands and tools, additional storage targets and cross-platform acceptance tests. |
| v1.0.0 | Windows installer with user and machine scope, a choice of installation directory and optional components. Support installation and upgrades without MCP. |

Add a new group when a meaningful capability or compatibility change lands. Keep routine fixes within the relevant range. Record release dates only after publication.
