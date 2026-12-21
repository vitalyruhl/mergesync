# MergeSync for WinGet

The [v0.3.0 submission](https://github.com/microsoft/winget-pkgs/pull/513107) uses the [released Windows x64 ZIP](https://github.com/vitalyruhl/mergesync/releases/tag/v0.3.0) and replaces the [closed 0.1.0 submission](https://github.com/microsoft/winget-pkgs/pull/509600). Check the catalog before offering a WinGet installation. If the required version is absent, use the [portable installation guide](../../docs/installation.md#windows). Use a [source build](../../docs/build.md) for prerelease testing.

## Check availability

```powershell
winget search --id vitalyruhl.MergeSync --exact --source winget
winget show --id vitalyruhl.MergeSync --exact --source winget --versions
```

Once the package appears in that search, check for existing commands and choose the user installation.

```powershell
Get-Command mergesync, ms -All -ErrorAction SilentlyContinue
winget install --id vitalyruhl.MergeSync --exact --source winget --scope user
mergesync --version
```

If another installation already provides `mergesync`, resolve that conflict first. The manifest exposes only `mergesync`. It leaves an existing `ms` command alone. Git and the x64 Visual C++ runtime are dependencies. The archive includes the [optional approval helper](../../docs/installation.md#optional-protected-profiles), which requires separate administrator setup.

## Stage a stable release

The 0.1.0 manifests here are historical examples. For 1.0.0 and later, stage the portable ZIP manifests from the matching stable source tag. Keep release candidates out of the catalog. Run the synthetic tests from the repository root with Python 3.11 or newer.

```powershell
python -IB packaging/winget/test_stage.py
```

After publication, download the exact Windows x64 ZIP from the tagged release. Set `$zip` to that local file, `$digest` to the independently verified SHA-256 from the release review and `$output` to a new directory outside the checkout. For 1.0.0 the asset must be named `mergesync-1.0.0-windows-x86_64.zip`.

The [staging script](stage.py) checks the Cargo versions, filename, digest, [Windows package layout](../windows/README.md) and all four x64 program resources. It runs offline on Windows, reads the programs as data and prints the generated version directory. Confirm that the installer URL serves the reviewed bytes and that the tagged license, documentation and release notes are available.

```powershell
$manifest = python -IB packaging/winget/stage.py $zip $output --sha256 $digest
if ($LASTEXITCODE -ne 0) { throw 'WinGet staging failed' }
winget validate --manifest $manifest
if ($LASTEXITCODE -ne 0) { throw 'WinGet validation failed' }
```

## Verify installation before submission

Use the [Microsoft contributor checklist](https://github.com/microsoft/winget-pkgs/blob/master/doc/FirstContribution.md) for installation testing. Prefer Windows Sandbox or a disposable VM. Local manifest installation requires administrative enablement. Restore the original policy after the test. Catalog installations do not need that setting.

Test from a non-elevated shell with no prior MergeSync installation. Use disposable profiles and projects.

```powershell
winget install --manifest $manifest --scope user --no-upgrade --dependency-source winget
winget list --name MergeSync
Get-Command mergesync -All
mergesync --version
mergesync --help
```

Check the package publisher and version, run a [signed two-client exchange](../../docs/workflows/signed.md#start-a-new-archive) and verify that removal preserves profiles and project files. A local manifest can register with a different product code from the catalog package. Identify the test entry before removing it. In separate disposable environments, check an existing `ms` alias, a conflicting `mergesync` command and an upgrade from the previous catalog package when available.

Check the status and reviewer feedback on [#513107](https://github.com/microsoft/winget-pkgs/pull/513107) before opening another request. Coordinate any pending first submission with the reviewers. After approval to submit, copy only the three generated YAML files under the matching `manifests/v/vitalyruhl/MergeSync/<version>/` path in the WinGet community repository. Review the diff and validate the copied directory again. Confirm the actual catalog version after acceptance.
