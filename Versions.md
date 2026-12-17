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

| Milestone | Target |
| --- | --- |
| v0.1.0 | First public release after CLI and MCP exchange unsigned plaintext successfully on a trusted SMB share. Include setup instructions, limitations and the roadmap. |
| v0.2.0 | Signing and publisher verification. |
| v0.3.0 | Optional encryption with independent signing and recovery. |
| v1.0.0-rc.1 | Remaining commands and tools, additional storage targets and cross-platform acceptance tests. |

Add a new group when a meaningful capability or compatibility change lands. Keep routine fixes within the relevant range. Record release dates only after publication.
