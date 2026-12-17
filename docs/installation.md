# Installation

[Overview](../README.md) · [Build from source](build.md) · [First synchronization](workflows/insecure.md)

The CLI is portable. Use a local copy of a trusted build for your operating system and architecture. If you have the source tree, follow the [build guide](build.md) first. Git must be available on PATH at runtime. Rust and Cargo are needed only on the build machine.

**Use `mergesync` as the primary command.** The CLI follows Git-style syntax. The optional alias `ms` invokes the same interface. MergeSync does not register a shell alias, install an `ms` command by default or replace an existing command. If `ms` is already taken, keep it and use `mergesync`. Check with `Get-Command ms -All` in PowerShell or `command -v ms` in a Unix shell before considering the alias.

Compare the SHA-256 of a transferred binary with a trusted value for the same filename, platform and build. Use a clean local directory containing only the primary executable for the commands below. This avoids shadowing an existing command if an earlier build left an optional alias in the build directory.

## Install only the primary command with Cargo

From the repository root, use `cargo install --path . --locked --bin mergesync`. This selects only the primary command and leaves an existing `ms` untouched. An unqualified Cargo installation may refuse a collision before it filters optional binaries. Keep the existing command and use the explicit `--bin mergesync` form. Never use `--force` to resolve this collision.

The following portable alternatives use a fresh directory. Pick a directory name that matches your build.

## Windows

Download the Windows x64 ZIP and `SHA256SUMS.txt` from the [v0.1.0 release](https://github.com/vitalyruhl/mergesync/releases/tag/v0.1.0). In the download directory, run `Get-FileHash -Algorithm SHA256 .\mergesync-0.1.0-windows-x86_64.zip` and compare the entire hash with the entry in `SHA256SUMS.txt`. Stop if the values differ. Extract the ZIP to a fresh directory, open PowerShell there and run `.\mergesync.exe --version`. Expect `mergesync 0.1.0`. The optional helper stays inactive until an administrator installs it. The ZIP does not register an alias.

For a local source build, run the following from the repository root in PowerShell.

```powershell
git --version
Get-FileHash -Algorithm SHA256 -LiteralPath .\target\release\mergesync.exe
$bin = Join-Path $env:LOCALAPPDATA 'MergeSync\bin-0.1.0'
New-Item -ItemType Directory -Path $bin -ErrorAction Stop
[IO.File]::Copy((Resolve-Path .\target\release\mergesync.exe).Path, (Join-Path $bin 'mergesync.exe'), $false)
$env:Path = "$bin;$env:Path"
Get-Command mergesync -All
mergesync --version
mergesync --help
```

For a portable copy, substitute its local directory for `.\target\release`. Check which program PowerShell resolves before running it. If an alias or another program owns the name, use the full executable path. The Windows build also needs a compatible runtime for its toolchain.

## Ubuntu

Build a native Linux executable. From the repository root, use a shell with Git available.

```sh
git --version
sha256sum ./target/release/mergesync
bin="$HOME/.local/mergesync-0.1.0"
mkdir -p "$HOME/.local"
mkdir "$bin" && cp -n ./target/release/mergesync "$bin/"
export PATH="$bin:$PATH"
command -v mergesync
mergesync --version
mergesync --help
```

The Ubuntu instructions still need a native platform test.

## Planned distribution

We plan to try a [WinGet package from a portable ZIP](https://devblogs.microsoft.com/commandline/windows-package-manager-1-4/) and an [Ubuntu package installable locally with APT](https://ubuntu.com/os/docs/latest/tutorial/learn-the-command-line/managing-software/). Availability through a configured APT repository is a separate step. Neither channel is available yet.

The plan calls for a native Ubuntu installation test with APT before MCP development. At v0.2.0, test WinGet and APT upgrades from v0.1.x with and without the optional MCP server. The CLI will remain usable on its own. The Windows installer planned for v1.0.0 will let you choose a user or machine installation, change the application directory and omit the MCP server. A CLI-only installation should stay CLI-only during upgrades. The UAC helper is independent of MCP.

## Optional protected profiles

The ordinary CLI needs no elevated installation. [OS approval](permissions.md) requires a separately installed helper that matches the exact CLI version. Have an administrator verify the executable and control its installation directory and parent. Do not grant normal accounts write or replacement access.

- Windows uses the system Program Files known folder and the fixed relative path `MergeSync\mergesync-approval.exe`. The helper creates protected per-checkout directories under that same MergeSync directory. Keep normal user access to the install directory read and execute only.
- The unverified Linux implementation expects the root-owned executable `/usr/local/libexec/mergesync-approval`, a root-owned `/etc/mergesync` directory, `/usr/bin/sudo` and `/usr/bin/setfacl`. Keep group and other write access disabled on the helper and its ancestors. Plan sudo policy with the administrator. Native Ubuntu acceptance is pending.

Check the [test matrix](status.md) before relying on this experimental feature. Test approval and cancellation in a disposable checkout first.

## Before connecting clients

1. Compare the running versions on every computer. Keep builds aligned for shared tests.
2. Keep executable files and local state separate from the shared exchange directory. Run as the ordinary user who has access to that exchange.
3. Start with the [two-client walkthrough](workflows/insecure.md). Only unsigned plaintext is available. Signing and encryption require future builds.

The PATH examples affect only the current shell and its children. Close the shell to undo them. Replacing an executable leaves [local configuration and state](settings.md) on disk. Keep those directories and the exchange intact during upgrades.
