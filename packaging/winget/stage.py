"""Stage WinGet manifests for a verified stable Windows ZIP without publishing."""
import argparse
from pathlib import Path
import re
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "windows"))
import build
import smoke


PACKAGE = "vitalyruhl.MergeSync"
REPO = "https://github.com/vitalyruhl/mergesync"
SCHEMA = "1.28.0"


def manifests(version, filename, digest):
    def document(kind, body):
        return (
            f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.{kind.lower()}.{SCHEMA}.schema.json\n\n"
            f"PackageIdentifier: {PACKAGE}\nPackageVersion: {version}\n"
            f"{body}\nManifestType: {kind}\nManifestVersion: {SCHEMA}\n"
        )

    return {
        f"{PACKAGE}.yaml": document("version", "DefaultLocale: en-US"),
        f"{PACKAGE}.installer.yaml": document("installer", f"""InstallerType: zip
NestedInstallerType: portable
NestedInstallerFiles:
- RelativeFilePath: mergesync.exe
  PortableCommandAlias: mergesync
Commands:
- mergesync
Dependencies:
  PackageDependencies:
  - PackageIdentifier: Git.Git
  - PackageIdentifier: Microsoft.VCRedist.2015+.x64
Installers:
- Architecture: x64
  InstallerUrl: {REPO}/releases/download/v{version}/{filename}
  InstallerSha256: {digest.upper()}"""),
        f"{PACKAGE}.locale.en-US.yaml": document("defaultLocale", f"""PackageLocale: en-US
Publisher: Vitaly Ruhl
PublisherUrl: https://github.com/vitalyruhl
PublisherSupportUrl: {REPO}/issues
Author: Vitaly Ruhl
PackageName: MergeSync
PackageUrl: {REPO}
License: GPL-3.0-only
LicenseUrl: {REPO}/blob/v{version}/LICENSE
ShortDescription: Sync selected project files and AI agent memories across computers using a trusted shared folder.
Description: |-
  MergeSync is a Git-inspired command-line tool that merges independent edits, flags conflicts and restores earlier revisions. It works with selected folders, including files ignored by Git.
  New file archives use signed plaintext by default. Anyone with read access can read the files. Encryption is optional. Keep an independent backup.
Moniker: mergesync
Tags:
- agent-memory
- cli
- file-sync
- git
- merge
- synchronization
ReleaseNotesUrl: {REPO}/releases/tag/v{version}
Documentations:
- DocumentLabel: First sync
  DocumentUrl: {REPO}/blob/v{version}/docs/workflows/signed.md"""),
    }


def stage(archive, digest, output):
    version = build.project_version()
    if (not re.fullmatch(r"[1-9][0-9]*\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", version)
            or archive.name != f"mergesync-{version}-windows-x86_64.zip"):
        raise ValueError("Expected the matching stable Windows x64 ZIP for a release from 1.0.0 onward")
    package = smoke.read_package(archive, digest)
    with tempfile.TemporaryDirectory(prefix="mergesync-winget-") as temp:
        # Inspect the four PE resources as data. Never launch an archived program.
        smoke.extract(package, Path(temp) / "package")
    output.mkdir(parents=True, exist_ok=False)
    directory = output / "manifests/v/vitalyruhl/MergeSync" / version
    directory.mkdir(parents=True)
    for name, content in manifests(version, archive.name, digest).items():
        with (directory / name).open("x", encoding="utf-8", newline="\n") as target:
            target.write(content)
    return directory


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path, help="Published Windows x64 ZIP")
    parser.add_argument("output", type=Path, help="New staging directory")
    parser.add_argument("--sha256", required=True, help="Independently verified release SHA-256")
    args = parser.parse_args()
    print(stage(args.archive, args.sha256, args.output))


if __name__ == "__main__":
    main()
