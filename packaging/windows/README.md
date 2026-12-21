# Windows x64 review ZIP

Run these checks as a regular user from the repository root. They require Windows x64, Python 3.11 or newer, Git for Windows and a trusted source tree. The assembly step also needs Cargo and its prepopulated offline cache for dependency notices. Follow the [build prerequisites](../../docs/build.md) for a new build.

The scripts create a portable archive and use disposable test data. They never install a program, enroll a real project, update the user's PATH or invoke the approval helper.

## Prepare the four release programs

Use a fresh PowerShell process. Choose an absolute private build directory and set `CARGO_HOME` to the verified offline cache before starting. Use a clean release output directory for each build. Remap the checkout, Cargo, Rust toolchain and build paths to keep local paths out of the programs.

```powershell
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_TARGET_DIR = $buildDirectory
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "--remap-path-prefix=$(Get-Location)=/build/mergesync"
    "--remap-path-prefix=$env:CARGO_HOME=/build/cargo"
    "--remap-path-prefix=$(rustc --print sysroot)=/build/rust"
    "--remap-path-prefix=$env:CARGO_TARGET_DIR=/build/target"
) -join [char]31
cargo build --locked --offline --release --all-features
```

Keep the same cache, toolchain and source tree for assembly. For an existing build, provide its actual release directory. Both Cargo manifests and all four PE resources must agree on the version. The packager reads the helper's Windows resource as data.

## Assemble and compare

For a branch build, keep the full prerelease version in the filename and in each executable. The package tests assemble an in-memory ZIP and check relative Markdown file links against its contents. Use a versioned source link for files that are only in the repository.

Choose a new directory for each run. The scripts use the Python standard library. The common notice collector runs offline in a private temporary directory.

```powershell
$bin = Join-Path $buildDirectory 'release'
$first = Join-Path $buildDirectory 'review-a'
$second = Join-Path $buildDirectory 'review-b'
python -IB packaging/windows/test_package.py
python -IB packaging/windows/build.py $bin $first
python -IB packaging/windows/build.py $bin $second
$sums = Get-Content -LiteralPath (Join-Path $first 'SHA256SUMS.txt')
if ($sums -cne (Get-Content -LiteralPath (Join-Path $second 'SHA256SUMS.txt'))) {
    throw 'Windows package digests differ'
}
$digest, $name = $sums -split '  ', 2
$zip = Join-Path $first $name
```

The ZIP uses sorted names, fixed timestamps, fixed file modes and a fixed compression level. Repeatability assumes identical input bytes and the same Python and zlib versions. A comparison of two assemblies does not establish that independent Rust builds are reproducible.

The file list preserves the [portable installation layout](../../docs/installation.md#windows). The root contains `mergesync.exe` and the inactive `mergesync-approval.exe`. Only `optional/` contains the alias and MCP server. The package includes the project license, public guides and artwork, selection defaults, and dependency notices under `licenses/`. Review the explicit public file list when adding a guide or asset.

During assembly, [the notice collector](../notices.py) walks the locked native Cargo dependency graph. For each external dependency it copies matching notice files from the crate or uses reviewed fallback texts with pinned checksums. Assembly fails if neither source provides notices. Inspect the artifact and retain the corresponding source and build evidence separately before authorizing any distribution.

## Run offline checks

For these locally built ZIPs, use the digest from the assembly step. For any received ZIP, obtain the expected digest independently from a trusted source. Use private local temporary storage and leave enough space for two extractions, client state, test keys and recovered copies.

```powershell
python -IB packaging/windows/smoke.py $zip --sha256 $digest
```

Before extraction, the smoke check verifies the ZIP digest and validates the package entries. Both assembly and smoke checks reject unexpected entries, name collisions, common local path patterns and recognizable private key material. The smoke check requires at least one notice and validates the names and text of the notices present. It does not reconstruct the Cargo graph or verify that every dependency has a notice.

After extraction, the smoke check verifies PE roles and versions and runs the CLI, optional alias and a read-only MCP session. A standalone command directory and an occupied alias name exercise command resolution. The child PATH omits Rust and the optional programs. A new signed encrypted fixture publishes and recovers a revision, including a check that a temporary file remains excluded.

For the upgrade rehearsal, supply the original v0.3.0 Windows x64 ZIP and its independently verified digest.

```powershell
python -IB packaging/windows/smoke.py $zip --sha256 $digest --previous-zip $previousZip --previous-sha256 $previousDigest
```

The older CLI creates a new signed plaintext archive and leaves an unpublished local edit. The candidate must preserve the project, profile, signing checkpoint, trust, local diff and archive bytes during inspection. The newer CLI then publishes revision 2 and recovers the original revision 1 in a separate directory. A separate disposable migration checks that 0.3.0 rejects a plaintext successor without modifying the archive or files. All working files, keys and archives belong to the temporary test. The rehearsal provides no evidence about installed services, protected profiles or remote providers.
