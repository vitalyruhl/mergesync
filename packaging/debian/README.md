# MergeSync Debian package

The package installs `/usr/bin/mergesync` and an inactive copy of the matching approval helper under `/usr/lib/mergesync/`. It does not create an `ms` alias, modify sudo policy, manage user profiles or install a background service. Git is a dependency. See the [installation guide](../../docs/installation.md#ubuntu) for local APT installation.

## Optional server and local upgrade test

For the 1.0.0 rehearsal, use separate builds for the candidate and the final release. The CLI and MCP binaries report their Cargo version. APT uses the Debian version for both packages.

| Source | Cargo version | Debian version | Repository |
| --- | --- | --- | --- |
| Reviewed RC1 commit | `1.0.0-rc.1` | `1.0.0~rc.1-1` | Disposable local test only |
| Approved stable tag `v1.0.0` | `1.0.0` | `1.0.0-1` | Eligible for [archive signing](#archive-signing) after review |

Before testing an upgrade, save the old packages and a matched copy of the archive, profile, client state and working files. Test a pending edit on a disposable signed plaintext profile before trying a separate encrypted destination. For a rollback, preserve any new work and restore the matching set together.

Run these commands from the repository root as a regular user. Install the [build prerequisites](#build-from-a-release-tag) plus `apt-utils`, `gnupg` and `gpgv`. Both rehearsals include the [MCP server](../../docs/mcp.md), which depends on the exact CLI package version. For a CLI-only build, omit `--with-mcp` and skip the two-package checks.

For RC1 on amd64, verify that `HEAD` is the reviewed candidate commit and inspect its tracked documentation before building. The builder copies the entire `docs/` directory, including hidden, untracked and ignored files present in the source directory. Use a fresh export of the reviewed commit so only tracked files enter the build. Keep the output separate.

```bash
set -euo pipefail
commit=$(git rev-parse --verify HEAD)
git ls-tree -r --name-only "$commit" -- docs/
src=$(mktemp -d)
out=$(mktemp -d)
git archive "$commit" | tar -xf - -C "$src"
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$commit")
export SOURCE_DATE_EPOCH
bash "$src/packaging/debian/build.sh" "$src" "$out" --with-mcp
rc='1.0.0~rc.1-1'
dpkg --compare-versions 0.3.0-1 lt "$rc"
dpkg --compare-versions "$rc" lt 1.0.0-1
cli="mergesync_${rc}_amd64.deb"
mcp="mergesync-mcp_${rc}_amd64.deb"
(cd "$out" && sha256sum --check "$cli.sha256" "$mcp.sha256")
for file in "$cli" "$mcp"; do
    test "$(dpkg-deb -f "$out/$file" Version)" = "$rc"
done
dpkg-deb -f "$out/$mcp" Depends | grep -F "mergesync (= $rc)"
bash "$src/packaging/debian/test-repository.sh" "$out/repo" "$out/$cli" "$out/$mcp"
```

The second script signs a flat repository with a disposable one-day key, verifies both signatures and removes the private key on exit. Use it only for isolated tests. Compare the printed SHA-256 values with your local copies before use. The signatures cover the APT archive metadata. Project snapshots use [separate signing keys](../../docs/workflows/signed.md). The smoke test uses Python 3 to exchange public keys directly between two disposable local clients.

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

## Archive signing

The [manual workflow](../../.github/workflows/apt.yml) prepares a flat amd64 archive for a reviewed release. It does not publish to Pages or change a client. Only the signing step receives key material. The signer reconstructs `Release` from the date, sizes and SHA-256 digests of the two indexes. It never downloads the Debian packages or runs a build.

### Local rehearsal

Use Ubuntu 24.04 with the build prerequisites, `apt-utils`, `gnupg`, `gpgv` and `openssl`. The two CI tests use simulated GitHub responses, synthetic packages and a temporary signing subkey. The expected negative cases include a bad signature after tampering.

```bash
python3 -IB packaging/debian/test_apt_release.py
bash packaging/debian/test-signing.sh
```

The end-to-end test below requires both amd64 packages from a stable `vMAJOR.MINOR.PATCH` tag. The release indexer rejects development, beta and release candidate versions. For prereleases, use [the disposable repository test](#optional-server-and-local-upgrade-test) with `test-repository.sh`.

For 1.0.0, wait for the approved stable tag. Set `REVIEWED_SHA` to the independently reviewed 40-character commit that passed the main push checks. From the repository root, export that tag and build both packages again. Never rename a candidate package. Use fresh directories without spaces. The test uses an isolated APT source and package lists without installing anything.

```bash
set -euo pipefail
tag=v1.0.0
commit=$(git rev-parse --verify "refs/tags/$tag^{commit}")
test "$commit" = "${REVIEWED_SHA:?Set the reviewed main commit}"
src=$(mktemp -d)
out=$(mktemp -d)
git archive "$commit" | tar -xf - -C "$src"
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$commit")
export SOURCE_DATE_EPOCH
bash "$src/packaging/debian/build.sh" "$src" "$out" --with-mcp
cli=mergesync_1.0.0-1_amd64.deb
mcp=mergesync-mcp_1.0.0-1_amd64.deb
(cd "$out" && sha256sum --check "$cli.sha256" "$mcp.sha256")
dpkg-deb -f "$out/$mcp" Depends | grep -F 'mergesync (= 1.0.0-1)'
work=$(mktemp -d)
mkdir -p "$work/archive/pool"
cp "$out/$cli" "$out/$mcp" "$work/archive/pool/"
GITHUB_REF="refs/tags/$tag" GITHUB_OUTPUT="$work/output" \
  python3 -I "$src/packaging/debian/apt_release.py" index "$work/archive"
INDEX_MANIFEST=$(sed -n 's/^manifest=//p' "$work/output") \
  RELEASE_SHA256=$(sed -n 's/^digest=//p' "$work/output") \
  python3 -I "$src/packaging/debian/apt_release.py" render | cmp - "$work/archive/Release"
bash "$src/packaging/debian/test-signing.sh" "$work/archive"
```

### Operator checks before enabling signing

1. Review the exact workflow and scripts on protected `main`. Restrict creation of release tags to the release owner and prevent updates and deletion. The protected-ref flag alone cannot establish those restrictions. Only tag reviewed commits that passed both main push jobs.
2. Preconfigure [environment protection](https://docs.github.com/en/actions/reference/workflows-and-actions/deployments-and-environments) for `apt-production`. Allow only release tags, require the repository owner as reviewer and disable administrator bypass. If self-review is blocked, another authorized maintainer must dispatch the run. Review every workflow that can target the environment. The approval check inside this workflow cannot protect against a different workflow on an untrusted tag.
3. Verify both public fingerprints, the absence of a usable primary secret and a local signature against an independently trusted public key. Never put the primary key in Actions. The two environment-only secrets are `APT_SIGNING_KEY` (armored, protected signing subkey export) and `APT_PASSPHRASE`. Review the environment protection and tag creation policy before provisioning.
4. Dispatch the workflow on a protected `vMAJOR.MINOR.PATCH` tag with the exact 40-character reviewed SHA. The workflow must also exist on the default branch. The tag and current main tip must match the latest successful main push CI revision. Inspect the package digests and Release metadata in the summary before approving. The signer checks the [run approval history](https://docs.github.com/en/rest/actions/workflow-runs#get-the-review-history-for-a-workflow-run) and rechecks the refs and CI. A rerun requires a fresh dispatch.
5. Keep `apt-unsigned` and `apt-signatures` from the same run together. Before any separate publication, verify both signatures with an independently trusted public key, compare the authenticated Release bytes, and verify index and package digests. The generated Release has no `Valid-Until` field. Set a freshness limit and refresh schedule before public use so that clients can reject stale signed metadata. Plan retention, rollback and rotation separately. Workflow artifacts expire after seven days.

## Build from a release tag

Use an ordinary user on Ubuntu with Git, a recent native Rust toolchain, build-essential, dpkg-dev and Python 3.11 or newer. Check that `cargo`, `rustc` and `rustdoc` resolve to the intended toolchain. The example uses the released 0.3.0 source and the packaging script from that same tag. For unreleased code, follow the branch build instructions above.

Run these commands from the MergeSync repository root in Bash. Choose a directory without spaces for the build. Use a fresh output directory for each build.

```bash
set -euo pipefail
tag=v0.3.0
src=$(mktemp -d)
out=$(mktemp -d)
git archive "$tag" | tar -xf - -C "$src"
export SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$tag")
export CARGO_BUILD_JOBS=2
cargo test --locked --manifest-path "$src/Cargo.toml"
bash "$src/packaging/debian/build.sh" "$src" "$out"
printf 'Package directory %s\n' "$out"
```

For an offline build, supply the dependencies matching the release lockfile with Cargo's directory source replacement and set `CARGO_NET_OFFLINE=true`. The build script resolves shared libraries with `dpkg-shlibdeps`, includes license notices and uses `dpkg-deb --root-owner-group`. Development versions use `~0dev.N`, `~beta.N` and `~rc.N` in Debian metadata to sort before the final release, in that order. Binaries retain their Cargo prerelease identifiers. Signed release staging still requires a stable tag. The Debian revision is `-1` for the first packaging of a release. Increment it if packaging changes require a replacement for the same upstream version.

## Test on a clean system

Verify the archive against a trusted checksum before installation. Check the package contents and the APT simulation before proceeding. Test in isolation from any previous installation.

```bash
deb="$out/mergesync_${tag#v}-1_amd64.deb"
dpkg-deb --info "$deb"
dpkg-deb --contents "$deb"
apt-get --simulate install "$deb"
```

Run the [APT installation](../../docs/installation.md#ubuntu), then run `bash packaging/debian/smoke.sh` as a normal user. It exercises two disposable clients, a nested working directory, an ignored file and changes in both directions. Check any existing `ms` command before and after the test. Remove the test package using APT and verify that unrelated files and profiles remain intact.

The optional protected profile feature requires separate administrator setup. Check it in an isolated test environment. Keep the helper and CLI at the same version. The package manager leaves manually provisioned files in `/usr/local` and protected state in `/etc/mergesync` under administrator control.
