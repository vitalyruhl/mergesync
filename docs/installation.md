# Installation

[Overview](../README.md) · [Build from source](build.md) · [First synchronization](workflows/signed.md)

The CLI is portable. Use a local copy of a trusted build for your operating system and architecture. If you have the source tree, follow the [build guide](build.md) first. Git must be available on PATH at runtime. Rust and Cargo are needed only on the build machine.

**Use `mergesync` as the primary command.** The CLI follows Git-style syntax. The optional alias `ms` invokes the same interface. MergeSync does not register a shell alias, install an `ms` command by default or replace an existing command. If `ms` is already taken, keep it and use `mergesync`. Check with `Get-Command ms -All` in PowerShell or `command -v ms` in a Unix shell before considering the alias.

Compare the SHA-256 of a transferred binary with a trusted value for the same filename, platform and build. Use a clean local directory containing only the primary executable for the commands below. This avoids shadowing an existing command if an earlier build left an optional alias in the build directory.

## Install only the primary command with Cargo

From the repository root, use `cargo install --path . --locked --bin mergesync`. This selects only the primary command and leaves an existing `ms` untouched. An unqualified Cargo installation may refuse a collision before it filters optional binaries. Keep the existing command and use the explicit `--bin mergesync` form. Never use `--force` to resolve this collision.

The following portable alternatives use a fresh directory. Pick a directory name that matches your build.

## Upgrade to v0.2.0

Pause all writers and stop running MCP servers. Keep independent copies of the shared archive, working files, profiles and local state, including pending work. Upgrade every client and any separately provisioned approval helpers before the first write. Verify `mergesync --version`, any optional binaries and the running MCP handshake all report `0.2.0`. Check `mergesync status` before resuming.

The reader accepts existing histories. Older clients reject the new timestamped manifests. For rollback, preserve any newer work separately and restore a matching backup of the archive and clients together. Never point an older client at a partially upgraded archive.

## Upgrade to v0.3.0

Pause all writers, back up each private profile and state together with the archive and use matching CLI and MCP builds. Verify the CLI and the restarted MCP server both report `0.3.0`. Existing profiles keep their current protection mode. Follow the [coordinated signing upgrade](workflows/signed.md#existing-unsigned-archives) separately. New configured archives default to signed plaintext. [Restricted writers](workflows/access.md) require compatible clients on every device. Older clients reject restricted settings. Roll back only with matched copies after preserving newer work. Optional [display labels](settings.md#snapshot-identity-and-local-audit) leave old revisions intact.

For the experimental one-way workflow, follow the [signed exchange rehearsal](exchange.md). The published v0.2.0 downloads do not contain this command. Keep previous binaries in a separate directory for recovery.

For a signed archive, include agents that share a folder across worktrees in the writer pause. A binary upgrade needs no new device key.

1. Before switching, record the project, archive ID, trusted keys, revision and head with `mergesync signing status --json`. Review `mergesync diff --json` and preserve unpublished files separately.
2. After switching, compare the same values and local changes before resuming writers. Stop on unexpected differences, conflicts, incoming work or pending transfers. Avoid running `sync` as a version check because it can publish local changes.

## Windows

Download the Windows x64 ZIP and `SHA256SUMS.txt` from the [v0.3.0 release](https://github.com/vitalyruhl/mergesync/releases/tag/v0.3.0). In the download directory, run `Get-FileHash -Algorithm SHA256 .\mergesync-0.3.0-windows-x86_64.zip` and compare the entire hash with the entry in `SHA256SUMS.txt`. Stop if the values differ. Extract the ZIP to a fresh directory, open PowerShell there and run `.\mergesync.exe --version`. Expect `mergesync 0.3.0`. The optional helper stays inactive until an administrator installs it. The ZIP does not register an alias. The `optional` subdirectory contains `mergesync-mcp.exe` and `ms.exe`. Both can stay unused. To enable the [MCP server](mcp.md), configure its absolute path for the intended project.

**Offline installation.** Transfer the original ZIP and checksum file over an approved channel. Verify the ZIP digest on the destination against a trusted release value obtained independently of the transfer folder. Use a private local copy for installation. Keep profiles, archives and signing keys off the software transfer share.

The v0.3.0 ZIP contains four executables. For a user installation, keep the licenses and select `mergesync.exe`, plus `optional\mergesync-mcp.exe` and `optional\ms.exe` if needed. The fourth executable, `mergesync-approval.exe`, belongs to the separate [protected profile setup](#optional-protected-profiles). Leave it unused for ordinary signed profiles.

**After changing PATH.** An open terminal or agent can pass its old PATH to a new child process. Restart the parent application and the MCP session. Run `Get-Command mergesync -All` in the new shell and compare the resolved path with the intended installation. Check the [running server version](mcp.md#start-a-session) separately.

For a local source build, run the following from the repository root in PowerShell.

```powershell
git --version
Get-FileHash -Algorithm SHA256 -LiteralPath .\target\release\mergesync.exe
$bin = Join-Path $env:LOCALAPPDATA 'MergeSync\bin-0.3.0'
New-Item -ItemType Directory -Path $bin -ErrorAction Stop
[IO.File]::Copy((Resolve-Path .\target\release\mergesync.exe).Path, (Join-Path $bin 'mergesync.exe'), $false)
$env:Path = "$bin;$env:Path"
Get-Command mergesync -All
mergesync --version
mergesync --help
```

For a portable copy, substitute its local directory for `.\target\release`. Check which program PowerShell resolves before running it. If an alias or another program owns the name, use the full executable path. The Windows build also needs a compatible runtime for its toolchain.

## Ubuntu

### Local Debian package

Tested on Ubuntu 24.04.5 AMD64. Download the [Debian package](https://github.com/vitalyruhl/mergesync/releases/download/v0.3.0/mergesync_0.3.0-1_amd64.deb) and its [SHA-256 checksum](https://github.com/vitalyruhl/mergesync/releases/download/v0.3.0/mergesync_0.3.0-1_amd64.deb.sha256) or [build the package](../packaging/debian/README.md). Run these commands from the directory containing both files. Stop if checksum verification fails. Run the APT command as an administrator, omitting `sudo` if already root.

```sh
sha256sum --check mergesync_0.3.0-1_amd64.deb.sha256
sudo apt install ./mergesync_0.3.0-1_amd64.deb
```

As your normal user, run `command -v mergesync` and `mergesync --version`. Expect `/usr/bin/mergesync` and `mergesync 0.3.0`. The package depends on Git and installs no `ms` alias. The approval helper ships inactive. The local package does not configure an APT repository for updates.

To use [MCP](mcp.md), also download the [matching server](https://github.com/vitalyruhl/mergesync/releases/download/v0.3.0/mergesync-mcp_0.3.0-1_amd64.deb) and its [checksum](https://github.com/vitalyruhl/mergesync/releases/download/v0.3.0/mergesync-mcp_0.3.0-1_amd64.deb.sha256). Verify both checksums before installing the pair.

```sh
sha256sum --check mergesync-mcp_0.3.0-1_amd64.deb.sha256
sudo apt install ./mergesync_0.3.0-1_amd64.deb ./mergesync-mcp_0.3.0-1_amd64.deb
mergesync-mcp --version
```

Remove the package with `sudo apt remove mergesync`. User profiles, project files and any separately provisioned approval helper remain in place.

### Portable build

Build a native Linux executable. From the repository root, use a shell with Git available.

```sh
git --version
sha256sum ./target/release/mergesync
bin="$HOME/.local/mergesync-0.3.0"
mkdir -p "$HOME/.local"
mkdir "$bin" && cp -n ./target/release/mergesync "$bin/"
export PATH="$bin:$PATH"
command -v mergesync
mergesync --version
mergesync --help
```

Use either the portable build or the system package. Check which executable the shell resolves before starting a sync.

## Planned distribution

The [WinGet submission for v0.1.0](https://github.com/microsoft/winget-pkgs/pull/509600) uses the published Windows x64 ZIP. Run `winget search --id vitalyruhl.MergeSync --exact --source winget` to check availability. Until it appears, use the direct download above.

Catalog and signed-repository upgrades remain separate verification steps. The CLI is usable on its own. The Windows installer planned for v1.0.0 will let you choose a user or machine installation, change the application directory and omit the MCP server. A CLI-only installation should stay CLI-only during upgrades. The UAC helper is independent of MCP.

## Optional protected profiles

The ordinary CLI needs no elevated installation. [OS approval](permissions.md) requires a separately installed helper that matches the exact CLI version. Have an administrator verify the executable and control its installation directory and parent. Do not grant normal accounts write or replacement access.

- Windows uses the system Program Files known folder and the fixed relative path `MergeSync\mergesync-approval.exe`. The helper creates protected per-checkout directories under that same MergeSync directory. Keep normal user access to the install directory read and execute only.
- On Ubuntu the packaged copy is `/usr/lib/mergesync/mergesync-approval`. To activate it, an administrator must provision a separate root-owned copy at `/usr/local/libexec/mergesync-approval` and a root-owned `/etc/mergesync` directory. The helper uses `/usr/bin/sudo` and `/usr/bin/setfacl` from the `sudo` and `acl` packages. Keep group and other write access disabled on both locations and their ancestors. Review the sudo policy with the administrator. Update the protected copy separately whenever the CLI version changes.

Check the [test matrix](status.md) before relying on this experimental feature. Test approval and cancellation in a disposable checkout first.

## Before connecting clients

1. Compare the running versions on every computer. Keep builds aligned for shared tests.
2. Keep executable files and local state separate from the shared exchange directory. Run as the ordinary user who has access to that exchange.
3. Use the [two-client walkthrough](workflows/insecure.md) for explicit unsigned use or the [signed walkthrough](workflows/signed.md) for new configured archives. Both store plaintext.

The PATH examples affect only the current shell and its children. Close the shell to undo them. Replacing an executable leaves [local configuration and state](settings.md) on disk. Keep those directories and the exchange intact during upgrades.
