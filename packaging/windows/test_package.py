"""Synthetic, offline package checks. No executable or provider is launched."""
import hashlib
import io
from pathlib import Path
import posixpath
import re
import sys
import tempfile
import unittest
from urllib.parse import unquote, urlsplit
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))


class PackageTests(unittest.TestCase):
    def setUp(self):
        self.assertTrue(Path(__file__).with_name("build.py").is_file(), "Missing Windows packager")
        import build

        self.build = build
        scratch = tempfile.TemporaryDirectory(prefix="mergesync-zip-test-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve(strict=True)
        self.binaries = self.root / "release"
        self.binaries.mkdir()
        for binary in ("mergesync.exe", "mergesync-approval.exe", "ms.exe", "mergesync-mcp.exe"):
            (self.binaries / binary).write_bytes(binary.encode())
        (self.binaries / "debug.pdb").write_bytes(b"private")
        self.notices = self.root / "licenses"
        notice = self.notices / "example-1.0.0" / "LICENSE-MIT"
        notice.parent.mkdir(parents=True)
        notice.write_bytes(b"Example notice\n")
        self.files = build.collect(self.binaries, self.notices)

    def test_exact_program_locations_and_reproducible_zip(self):
        archive = self.build.zip_bytes(self.files)
        self.assertEqual(archive, self.build.zip_bytes(dict(reversed(self.files.items()))))
        with zipfile.ZipFile(io.BytesIO(archive)) as package:
            self.assertEqual(
                {p for p in package.namelist() if p.endswith(".exe")},
                {"mergesync.exe", "mergesync-approval.exe", "optional/ms.exe",
                 "optional/mergesync-mcp.exe"},
            )
            for name in ("docs/installation.md", "docs/workflows/encrypted.md", "LICENSE",
                         "docs/assets/mergesync.ico", ".github/CONTRIBUTING.md",
                         "config/selection.json", "docs/coverage.md"):
                self.assertEqual(package.read(name), (self.build.ROOT / name).read_bytes())
            self.assertEqual(package.read("licenses/example-1.0.0/LICENSE-MIT"), b"Example notice\n")
            self.assertNotIn("debug.pdb", package.namelist())
            self.assertIsNone(package.testzip())

    def test_packaged_markdown_links_resolve_inside_zip(self):
        # Check inline file links against the archive, independent of the checkout.
        with zipfile.ZipFile(io.BytesIO(self.build.zip_bytes(self.files))) as package:
            names = set(package.namelist())
            for name in sorted(names):
                if not name.endswith(".md"):
                    continue
                markdown = package.read(name).decode("utf-8")
                for link in re.findall(r"\]\(([^\s)]+)", markdown):
                    url = urlsplit(link)
                    if url.scheme or url.netloc or not url.path:
                        continue
                    target = posixpath.join(posixpath.dirname(name), unquote(url.path))
                    with self.subTest(page=name, link=link):
                        self.assertTrue(posixpath.normpath(target) in names,
                                        f"Missing ZIP entry for {link}")

    def test_incomplete_or_private_payload_is_refused(self):
        for missing in ("LICENSE", "optional/ms.exe", "docs/installation.md",
                        "licenses/example-1.0.0/LICENSE-MIT"):
            with self.subTest(missing=missing), self.assertRaises(ValueError):
                self.build.zip_bytes({k: v for k, v in self.files.items() if k != missing})
        for name in ("ms.exe", "optional/mergesync-approval.exe", "docs/profile.json",
                     "licenses/../unsafe/LICENSE", "licenses/secret/key.txt",
                     "licenses/case/LICENse.", "licenses/CON/LICENSE",
                     "licenses/example-1.0.0/LICENSE.exe", "licenses/dep/LICENSE-MIT.cmd"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.build.zip_bytes({**self.files, name: b"bad"})
        with self.assertRaises(ValueError):
            self.build.zip_bytes({**self.files, "licenses/Example-1.0.0/LICENSE-MIT": b"aliased"})

    def test_rejects_build_paths_in_narrow_and_wide_strings(self):
        for path in (r"Z:\build\work\crate.rs", "D:/Users/someone/test", "/home/builder/.cargo"):
            for encoding in ("utf-8", "utf-16-le"):
                with self.subTest(path=path, encoding=encoding), self.assertRaises(ValueError):
                    self.build.zip_bytes({**self.files, "mergesync.exe": b"\x01" + path.encode(encoding)})

    def test_notice_folders_must_contain_text_and_never_include_private_keys(self):
        notice = "licenses/example-1.0.0/LICENSE-MIT"
        for sample in (b"\x00bad", b"AGE-SECRET-KEY-PQ-1" + b"A" * 40,
                       b"-----BEGIN OPENSSH PRIVATE KEY-----\n"):
            with self.subTest(sample=sample[:5]), self.assertRaises(ValueError):
                self.build.zip_bytes({**self.files, notice: sample})
        (self.notices / "empty-1.0").mkdir()
        with self.assertRaises(ValueError):
            self.build.collect(self.binaries, self.notices)

    def test_hash_and_extraction_require_a_matching_artifact(self):
        import smoke

        bundle = self.build.write_package(self.files, "0.4.0-dev.3", self.root / "out")
        digest = hashlib.sha256(bundle.read_bytes()).hexdigest()
        self.assertEqual(bundle.name, "mergesync-0.4.0-dev.3-windows-x86_64.zip")
        self.assertEqual((bundle.parent / "SHA256SUMS.txt").read_bytes(),
                         (digest + "  " + bundle.name + "\n").encode())
        with self.assertRaises(FileExistsError):
            self.build.write_package(self.files, "0.4.0-dev.3", bundle.parent)
        with self.assertRaises(ValueError):
            smoke.read_package(bundle, "0" * 64)
        self.assertEqual(smoke.read_package(bundle, digest.upper())[1], self.files)
        with zipfile.ZipFile(bundle, "a") as bad:
            bad.writestr("../escaped.txt", "bad")
        with self.assertRaises(ValueError):
            smoke.read_package(bundle, hashlib.sha256(bundle.read_bytes()).hexdigest())
        self.assertFalse((bundle.parent / "escaped.txt").exists())

    def test_each_windows_resource_must_match_the_product_version_and_role(self):
        for description, version in (("MergeSync CLI alias", "0.4.0"), ("MergeSync", "0.3.0")):
            metadata = dict(ProductName="MergeSync", FileDescription=description,
                            ProductVersion=version, FileVersion=version)
            with self.assertRaises(ValueError):
                self.build.check_version("mergesync.exe", "0.4.0", metadata)
        with self.assertRaises(ValueError):
            self.build.check_architecture(b"MZ" + bytes(512))


if __name__ == "__main__":
    unittest.main()
