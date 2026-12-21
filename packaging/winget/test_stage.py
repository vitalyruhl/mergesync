"""Offline WinGet checks using synthetic ZIPs. No packaged program is run."""
import hashlib
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import stage
from stage import build


class StageTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="mergesync-winget-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.output = self.root / "staging"
        self.version = "1.0.0"
        pe = bytearray(90)
        pe[:2] = b"MZ"
        pe[60] = 64
        pe[64:70] = b"PE\0\0\x64\x86"
        pe[88:] = b"\x0b\x02"
        self.files = dict.fromkeys(build.PUBLIC_FILES, b"example")
        self.files["licenses/example-1.0.0/LICENSE"] = b"example"
        self.files.update(dict.fromkeys(build.PROGRAMS, bytes(pe)))
        self.cargo = self.enterContext(patch.object(build, "project_version", return_value=self.version))
        self.enterContext(patch.object(build, "version_strings", self.fields))

    def fields(self, path):
        name = next(name for name in build.PROGRAMS if Path(name).name == path.name)
        return dict(ProductName="MergeSync", ProductVersion=self.version, FileVersion=self.version,
                    FileDescription=build.PROGRAMS[name])

    def package(self, version="1.0.0"):
        path = build.write_package(self.files, version, self.root / version)
        return path, hashlib.sha256(path.read_bytes()).hexdigest()

    def test_release(self):
        archive, digest = self.package()
        directory = stage.stage(archive, digest, self.output)
        self.assertEqual(directory, self.output / "manifests/v/vitalyruhl/MergeSync/1.0.0")
        manifests = {p.name: p.read_text(encoding="utf-8") for p in directory.iterdir()}
        version = manifests.pop("vitalyruhl.MergeSync.yaml")
        installer = manifests.pop("vitalyruhl.MergeSync.installer.yaml")
        locale = manifests.pop("vitalyruhl.MergeSync.locale.en-US.yaml")
        self.assertEqual(manifests, {})
        for manifest in (version, installer, locale):
            self.assertIn("PackageIdentifier: vitalyruhl.MergeSync\nPackageVersion: 1.0.0\n", manifest)
            self.assertIn("ManifestVersion: 1.28.0\n", manifest)
        self.assertIn("DefaultLocale: en-US\nManifestType: version", version)
        self.assertIn("InstallerType: zip\nNestedInstallerType: portable", installer)
        self.assertIn("RelativeFilePath: mergesync.exe\n  PortableCommandAlias: mergesync\n"
                      "Commands:\n- mergesync\nDependencies:", installer)
        self.assertIn("PackageIdentifier: Git.Git", installer)
        self.assertIn("PackageIdentifier: Microsoft.VCRedist.2015+.x64", installer)
        self.assertIn("Architecture: x64", installer)
        self.assertIn("https://github.com/vitalyruhl/mergesync/releases/download/v1.0.0/"
                      f"{archive.name}\n  InstallerSha256: {digest.upper()}\n", installer)
        self.assertIn("/blob/v1.0.0/docs/workflows/signed.md", locale)
        self.assertIn("/releases/tag/v1.0.0", locale)
        self.assertIn("/blob/v1.0.0/LICENSE", locale)
        with self.assertRaises(FileExistsError):
            stage.stage(archive, digest, self.output)

    def test_no_prerelease_or_mismatched_cargo(self):
        for version in ("1.0.0-dev.1", "1.0.0-beta.1", "1.0.0-rc.1", "1.0.1"):
            with self.subTest(version=version):
                self.cargo.return_value = version if "-" in version else self.version
                with self.assertRaisesRegex(ValueError, "stable"):
                    stage.stage(*self.package(version), self.output)
                self.assertFalse(self.output.exists())

    def test_no_relabelled_candidate(self):
        package = self.package()
        self.version = "1.0.0-rc.1"
        with self.assertRaisesRegex(ValueError, "Incorrect version"):
            stage.stage(*package, self.output)
        self.assertFalse(self.output.exists())

    def test_no_mismatched_digest(self):
        archive, _ = self.package()
        with self.assertRaisesRegex(ValueError, "SHA-256 mismatch"):
            stage.stage(archive, "0" * 64, self.output)
        self.assertFalse(self.output.exists())

    def test_all_programs_must_be_x64(self):
        self.files["optional/mergesync-mcp.exe"] = b"wrong architecture"
        with self.assertRaisesRegex(ValueError, "Windows x64"):
            stage.stage(*self.package(), self.output)
        self.assertFalse(self.output.exists())


if __name__ == "__main__":
    unittest.main()
