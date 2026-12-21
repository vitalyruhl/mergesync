"""Focused tests for offline package notice collection. Run with python -IB."""
import importlib.util
import os
import tempfile
import unittest
from pathlib import Path


MODULE = Path(__file__).with_name("notices.py")
SPEC = importlib.util.spec_from_file_location("notices", MODULE)
notices = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(notices)


class Notices(unittest.TestCase):
    def test_build_uses_the_supplied_tree_even_if_the_tag_predates_the_collector(self):
        source = self.root / "tag"
        source.mkdir()
        (source / "Cargo.lock").write_text(
            '[[package]]\nname="example"\nversion="1"\n'
            f'source="{notices.REGISTRY}"\nchecksum="fixture"\n', encoding="utf-8"
        )
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(source)
        module = importlib.util.module_from_spec(SPEC)
        SPEC.loader.exec_module(module)
        self.assertEqual(list(module.locked_checksums()), [("example", "1")])
        self.assertEqual(module.read_sources(), self.sources)

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.out = self.root / "output"
        self.package = {"name": "age", "version": "0.13.0",
                        "source": notices.REGISTRY, "manifest_path": str(self.root / "Cargo.toml")}
        self.lock = notices.locked_checksums()
        self.sources = notices.read_sources()

    def collect(self):
        notices.collect(self.out, [self.package], self.lock, self.sources)

    def test_six_reviewed_sources_including_shared_license(self):
        self.assertEqual(len(self.sources["packages"]), 6)
        packages = [dict(self.package, name=item["name"], version=item["version"])
                    for item in self.sources["packages"]]
        notices.collect(self.out, packages, self.lock, self.sources)
        self.assertEqual(len(list(self.out.iterdir())), 6)
        for directory in self.out.iterdir():
            self.assertTrue(list(directory.glob("LICENSE-*")))
            self.assertIn("https://github.com/", (directory / "NOTICE-source.txt").read_text())
        self.assertEqual((self.out / "age-0.13.0/LICENSE-MIT").read_bytes(),
                         (self.out / "age-core-0.13.0/LICENSE-MIT").read_bytes())

    def test_missing_license_requires_review(self):
        self.package["version"] = "0.13.1"
        with self.assertRaisesRegex(ValueError, "Review missing license"):
            self.collect()
        self.assertFalse(self.out.exists())

    def test_wrong_package_checksum(self):
        self.lock[("age", "0.13.0")] = "0" * 64
        with self.assertRaisesRegex(ValueError, "checksum"):
            self.collect()
        self.assertFalse(self.out.exists())

    def test_changed_license_text(self):
        self.sources["files"]["age/LICENSE-MIT"]["sha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "digest"):
            self.collect()
        self.assertFalse(self.out.exists())

    def test_existing_destination_is_untouched(self):
        self.out.mkdir()
        with self.assertRaises(FileExistsError):
            self.collect()
        self.assertEqual(list(self.out.iterdir()), [])

    def test_packaged_texts_take_precedence(self):
        (self.root / "LICENSE").write_bytes(b"upstream\r\n")
        (self.root / "NOTICE.md").write_bytes(b"notice")
        (self.root / "README.md").write_bytes(b"skip")
        self.collect()
        directory = self.out / "age-0.13.0"
        self.assertEqual(sorted(p.name for p in directory.iterdir()), ["LICENSE", "NOTICE.md"])
        self.assertEqual((directory / "LICENSE").read_bytes(), b"upstream\r\n")


if __name__ == "__main__":
    unittest.main()
