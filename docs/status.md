# Implementation and test status

[Overview](../README.md) · [Versions](../Versions.md) · [Permissions](permissions.md)

Development build **0.0.16**. Agent tests use synthetic data. HITL means human-in-the-loop acceptance by an operator. A pending or unavailable test leaves that combination unverified.

| Function or platform | Implementation | Agent verification | HITL |
| --- | --- | --- | --- |
| Windows CLI, profiles and file selection | Implemented | Passed locally and on a second Windows client | Pending |
| Git-inspired syntax and optional `ms` alias | Implemented | Windows build, command collision and long form passed | Pending |
| Unsigned two-way sync, restore and merge | Implemented | Two Windows clients on SMB passed | Pending |
| Product Git push, conflicts and retry | Implemented | Disposable Git remotes, reviewed conflict and locked target passed | Pending |
| Local restart and shared reset | Implemented | Both clients initiated resets. Empty pull preserved excluded data and Git metadata | Pending |
| Forced peer decisions | Implemented | Pull, sync and push passed across the two SMB clients. Reused and stale tokens rejected | Pending |
| Windows UAC and protected profiles | Experimental | Built. Default off, non-interactive denial and forged local setting tested | Joint approval, cancellation and ACL checks pending |
| Ubuntu CLI without sudo | Unix code present | No native test | Planned on a separate VPS |
| Ubuntu protected profiles with sudo | Experimental Linux code | No native build or test | Planned on a separate VPS |
| macOS | Portable code may apply. OS approval unsupported | No build or test | No test host available |
| MCP, signing and encryption | Planned | Pending | Pending |

## Limits of this run

The Windows suite passed 45 tests in each build configuration, with and without the optional alias. Two additional tests ran on the SMB target. The two clients and a fresh restore matched four files after a shared restart. A competing reset blocked publication. Review and conflict resolution preserved the outstanding change. Storage tests check competing writers and non-replacing publication. The two-machine run uses an existing authenticated SMB session. An exclusive file lock exercises denial, pending replay and incomplete cleanup. A real network outage, a new credential challenge and authentication denial remain unverified.

For a new platform, record the exact build, OS, filesystem, commands and observed results before changing its status. An implementation alone does not establish support.
