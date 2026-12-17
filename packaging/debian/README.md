# MergeSync Debian package

The package installs `/usr/bin/mergesync` and an inactive copy of the matching approval helper under `/usr/lib/mergesync/`. It does not create an `ms` alias, modify sudo policy, manage user profiles or install a background service. Git is a dependency. See the [installation guide](../../docs/installation.md#ubuntu) for local APT installation.

## Optional server and local upgrade test

For development sources with the [MCP feature](../../docs/mcp.md), use the commands below as a regular user. Install the build prerequisites below plus `apt-utils`, `gnupg` and `gpgv`. Use a fresh output directory each time. Omit `--with-mcp` to build the CLI package alone. The server package depends on the exact CLI package version.

```bash
out=$(mktemp -d)
bash packaging/debian/build.sh "$PWD" "$out" --with-mcp
bash packaging/debian/test-repository.sh "$out/repo" "$out"/*.deb
```

The second script signs a flat repository with a disposable one-day key, verifies both signatures and removes the private key on exit. Use it only for isolated tests. Compare the printed SHA-256 values with your local copies before use. The signatures cover the archive metadata. Project snapshots remain unsigned plaintext.

On a disposable Ubuntu system, stage the verified repository in a fresh root-owned directory readable by `_apt`. For example, with the directory at `/srv/mergesync-test`, use a separate test source list containing this line.

```text
deb [signed-by=/srv/mergesync-test/signing.gpg] file:/srv/mergesync-test ./
```

Use the same isolated APT options for each operation. Start with the previous CLI package installed and a backed-up synthetic profile. Confirm the simulated upgrade only affects the intended packages.

```bash
lab=$(mktemp -d)
chmod 755 "$lab"
mkdir "$lab/lists" "$lab/cache"
echo 'deb [signed-by=/srv/mergesync-test/signing.gpg] file:/srv/mergesync-test ./' > "$lab/test.list"
apt_test=(sudo apt-get -o Dir::Etc::sourcelist="$lab/test.list" -o Dir::Etc::sourceparts=-
          -o Dir::State::lists="$lab/lists" -o Dir::Cache="$lab/cache" -o APT::Update::Error-Mode=any)
"${apt_test[@]}" update
"${apt_test[@]}" -s install --only-upgrade mergesync
"${apt_test[@]}" install --only-upgrade mergesync
bash packaging/debian/smoke.sh
"${apt_test[@]}" install mergesync-mcp
bash packaging/debian/smoke.sh
```

The server check uses Python 3. For an existing two-package installation, upgrade both names together. Verify the original profile, permissions and restored bytes before and after removing the test packages. In separate copies, change `InRelease` and expect signature rejection on update, then change a package under the original signed index and expect a hash mismatch on download. Never disable verification. See [APT archive authentication](https://manpages.debian.org/stable/apt/apt-secure.8.en.html) for key management. Public hosting and production keys require separate planning.

## Build from a release tag

Use an ordinary user on Ubuntu with Git, a recent native Rust toolchain, build-essential, dpkg-dev and Python 3. Check that `cargo`, `rustc` and `rustdoc` resolve to the intended toolchain. The first build used Ubuntu 24.04.5 AMD64 and Rust 1.91.1. The packaging scripts live in the development checkout and accept the release source tree as a separate input.

Run these commands from the MergeSync repository root in Bash. Choose a directory without spaces for the build. Use a fresh output directory for each build.

```bash
set -euo pipefail
tag=v0.1.0
src=$(mktemp -d)
out=$(mktemp -d)
git archive "$tag" | tar -xf - -C "$src"
export SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$tag")
export CARGO_BUILD_JOBS=2
cargo test --locked --manifest-path "$src/Cargo.toml"
bash packaging/debian/build.sh "$src" "$out"
printf 'Package directory %s\n' "$out"
```

For an offline build, supply the dependencies matching the release lockfile with Cargo's directory source replacement and set `CARGO_NET_OFFLINE=true`. The build script resolves shared libraries with `dpkg-shlibdeps`, includes license notices and uses `dpkg-deb --root-owner-group`. The Debian revision is `-1` for the first packaging of a release. Increment it if packaging changes require a replacement for the same upstream version.

## Test on a clean system

Verify the archive against a trusted checksum before installation. Check the package contents and the APT simulation before proceeding. Test in isolation from any previous installation.

```bash
deb="$out/mergesync_0.1.0-1_amd64.deb"
dpkg-deb --info "$deb"
dpkg-deb --contents "$deb"
apt-get --simulate install "$deb"
```

Run the [APT installation](../../docs/installation.md#ubuntu), then run `bash packaging/debian/smoke.sh` as a normal user. It exercises two disposable clients, a nested working directory, an ignored file and changes in both directions. Check any existing `ms` command before and after the test. Remove the test package using APT and verify that unrelated files and profiles remain intact.

The optional protected profile feature requires separate administrator setup. Check it in an isolated test environment. Keep the helper and CLI at the same version. The package manager leaves manually provisioned files in `/usr/local` and protected state in `/etc/mergesync` under administrator control.
