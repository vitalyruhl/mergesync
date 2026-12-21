# MergeSync for WinGet

The [v0.3.0 submission](https://github.com/microsoft/winget-pkgs/pull/513107) uses the [released Windows x64 ZIP](https://github.com/vitalyruhl/mergesync/releases/tag/v0.3.0) and replaces the [closed 0.1.0 submission](https://github.com/microsoft/winget-pkgs/pull/509600). Check the catalog before offering a WinGet installation. If the required version is absent, use the [portable installation guide](../../docs/installation.md#windows). Build the unreleased 0.4.0 branch from source for testing.

## Check availability

```powershell
winget search --id vitalyruhl.MergeSync --exact --source winget
```

Once the package appears in that search, check for existing commands and choose the user installation.

```powershell
Get-Command mergesync, ms -All -ErrorAction SilentlyContinue
winget install --id vitalyruhl.MergeSync --exact --source winget --scope user
mergesync --version
```

If another installation already provides `mergesync`, resolve that conflict first. The manifest exposes only `mergesync`. It leaves an existing `ms` command alone. Git and the x64 Visual C++ runtime are dependencies. The archive includes the [optional approval helper](../../docs/installation.md#optional-protected-profiles), which requires separate administrator setup.

## Verify a manifest before submission

Validate the entire version directory together. The checked-in 0.1.0 files below are a historical example. For a submission, point `$manifest` at the matching version directory from the WinGet contribution branch.

```powershell
$manifest = 'packaging/winget/manifests/v/vitalyruhl/MergeSync/0.1.0'
winget validate --manifest $manifest
```

Use the [Microsoft contributor checklist](https://github.com/microsoft/winget-pkgs/blob/master/doc/FirstContribution.md) for installation testing. Prefer Windows Sandbox or a disposable VM. Local manifest installation requires administrative enablement. Restore the original policy after the test. Catalog installations do not need that setting.

Test from a non-elevated shell with no prior MergeSync installation. Use disposable profiles and projects.

```powershell
winget install --manifest $manifest --scope user --no-upgrade --dependency-source winget
winget list --name MergeSync
Get-Command mergesync -All
mergesync --version
mergesync --help
```

Check the package publisher and version, run a [two-client exchange](../../docs/workflows/insecure.md#first-exchange-between-two-clients) and verify that removal preserves profiles and project files. A local manifest can register with a different product code from the catalog package. Identify the test entry before removing it.

For each new version, use a new directory and the actual release URL and SHA-256. Submit only the three YAML files under the matching `manifests/` path in the WinGet community repository. Keep the version of the installed package separate from the current development build.
