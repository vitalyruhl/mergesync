# Build and test

[Overview](../README.md) · [Installation](installation.md) · [Contribution rules](../contribution.md)

Use stable Rust with support for the 2024 edition, Cargo, Git and a native linker. For Windows with the MSVC toolchain, install the C++ build tools and Windows SDK. On Ubuntu, use the native build toolchain. To build the release candidate, use the reviewed `1.0.0-rc.1` source tree. Run these commands at the repository root.

```sh
rustc --version
cargo --version
git --version
cargo build --locked --release
./target/release/mergesync --version
```

Expect `mergesync 1.0.0-rc.1` for the candidate. Cargo builds `mergesync` and the separate `mergesync-approval` helper in `target/release` with the platform suffix. The helper is inactive there. The primary executable is sufficient for ordinary sync. Follow the [installation checks](installation.md) before sharing a build. When dependencies are cached, add `--offline` to Cargo commands.

On Windows, the build embeds [the application icon](assets/mergesync.ico) and the Cargo package version in each executable. The CLI, helper and optional alias have distinct file descriptions in Windows Explorer. The MSVC build uses the Windows SDK resource compiler (`rc.exe`). Other target operating systems skip this step.

To build and test the optional `ms` alias explicitly, use `cargo build --locked --release --features short-alias` and `cargo test --locked --all-features`. Cargo can leave output from older builds in this directory. Copy only the names you intend to use. Never install or expose an `ms` alias if that name is already in use.

Build the [optional MCP server](mcp.md) with `cargo build --release --locked --features mcp`. Test the CLI alone with `cargo test --locked` and the complete feature set with `cargo test --locked --all-features`.

## Continuous integration

[MergeSync CI](https://github.com/vitalyruhl/mergesync/actions/workflows/ci.yml) runs on pull requests and pushes to `main`. Both Ubuntu 24.04 and Windows Server 2025 check formatting, run Clippy, test the default and optional CLI features, run the storage tests and build release binaries. Each runner uses a local temporary directory. Two-host SMB, network interruption and interactive approval tests remain separate.

Windows also checks ZIP packaging and WinGet staging. Ubuntu tests APT release checks and disposable signatures. See `packaging/debian/README.md` in the matching source tree. The separate manual archive workflow requires a protected stable release tag and owner approval. Use disposable signing for candidate tests. Routine CI uses no signing secrets.

## Verification

Run the checks below with the Rust formatting and Clippy components installed. During development, start with the focused test for the behavior you are changing.

The integration tests use temporary synthetic directories and require Git on PATH. The test filesystem must allow hard links and directory junctions on Windows or symbolic links on Unix.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
```

For the optional storage tests, set `MERGESYNC_TEST_DIRECTORY` to an absolute path on a trusted, disposable test share and run `cargo test --locked --test shared_target -- --ignored`. Two independent clients on the test machine race to publish changes. The tests also check that the target refuses to replace an occupied revision. Each test creates and removes its own temporary subdirectory.

Use a fresh disposable target for destructive recovery scenarios. Never run these experiments on working project data or an existing backup. An on-machine race test does not establish two-host SMB support for a new build.

Version 0.3.0 supports [unsigned](workflows/insecure.md) and [signed plaintext](workflows/signed.md). From 0.4.0-dev.1 the build also includes the [age library](https://docs.rs/age/0.13.0/age/) for [optional archive encryption](workflows/encrypted.md). No external age executable is needed. Run `cargo test --locked --all-features --test project_config encryption::` for the focused CLI and MCP checks.

For the release candidate, run these additional tests with Git available and a local temporary directory that permits links. The local SFTP rehearsal in `tests/storage/connector_sftp.md` requires an existing OpenSSH SFTP server executable. It uses process pipes and disposable directories.

```sh
cargo test --locked --all-features --test project_config protection::
cargo test --locked --all-features --test project_config clean::
cargo test --locked --all-features --test connector
```

## Review packages

Use Python 3.11 or newer. After a locked native build, run the offline checks from the source root. The output directory must be new.

```sh
python -IB packaging/test_notices.py
python -IB packaging/notices.py target/notice-review
```

The collector uses the host's normal and build dependencies. It copies notices from the exact crates used for the build. For crates that omit the texts, `packaging/notice-sources/manifest.json` pins the package checksum, upstream source and text digest. Review new versions against their upstream repositories before updating the manifest. An unknown omission stops packaging. The bundled `NOTICE-source.txt` files record the provenance of these additional texts.

See `packaging/windows/README.md` for the portable ZIP and upgrade check, `packaging/debian/README.md` for the Debian packages and `tests/storage/pilot_sftp.md` for the separate Windows SFTP test worker. The worker is excluded from both packages.
