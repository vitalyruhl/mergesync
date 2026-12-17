# Implementation and test status

[Overview](../README.md) · [Versions](../Versions.md) · [Permissions](permissions.md)

Development build **0.0.16**. Agent tests use synthetic data. HITL means human-in-the-loop acceptance by an operator. A pending or unavailable test leaves that combination unverified.

| Function or platform | Implementation | Agent verification | HITL |
| --- | --- | --- | --- |
| Windows CLI, profiles and file selection | Implemented | Passed locally and on a second Windows client | Existing profile migration and status passed on Windows. File selection pending |
| Git-inspired syntax and optional `ms` alias | Implemented | Windows build, command collision and long form passed | Pending |
| Unsigned two-way sync, restore and merge | Implemented | Two Windows clients on SMB passed | Sync and push passed on a protected client. Restore and merge pending |
| Product Git push, conflicts and retry | Implemented | Disposable Git remotes, reviewed conflict and locked target passed | Pending |
| Local restart and shared reset | Implemented | Both clients initiated resets. Empty pull preserved excluded data and Git metadata | Passed on the protected client, including cancellation and restart recovery |
| Forced peer decisions | Implemented | Pull, sync and push passed across the two SMB clients. Reused and stale tokens rejected | Peer rejected a stale token and accepted the reviewed pull with UAC off. Protected force operations pending |
| Windows UAC and protected profiles | Experimental | Built. Default off, non-interactive denial and forged local setting tested | Approval, denial and file access checks passed for an existing profile. Fresh setup and disabling pending |
| Ubuntu CLI without sudo | Unix code present | No native test | Planned on a separate VPS |
| Ubuntu protected profiles with sudo | Experimental Linux code | No native build or test | Planned on a separate VPS |
| macOS | Portable code may apply. OS approval unsupported | No build or test | No test host available |
| MCP, signing and encryption | Planned | Pending | Pending |

## Limits of this run

During joint Windows testing, `require_UAC` was enabled only on the VM. The VM published revision 1 after the reset. All 21 files on the receiving PC matched their pre-reset SHA-256 hashes after the forced pull. In an ordinary VM terminal, creating and editing a source file and running `git status` succeeded. Git staging and commits under this configuration remain unverified.

The Windows suite passed 45 tests in each build configuration, with and without the optional alias. Two additional tests ran on the SMB target. The two clients and a fresh restore matched four files after a shared restart. A competing reset blocked publication. Review and conflict resolution preserved the outstanding change. Storage tests check competing writers and non-replacing publication. The two-machine run uses an existing authenticated SMB session. An exclusive file lock exercises denial, pending replay and incomplete cleanup. A real network outage, a new credential challenge and authentication denial remain unverified.

For a new platform, record the exact build, OS, filesystem, commands and observed results before changing its status. An implementation alone does not establish support.
