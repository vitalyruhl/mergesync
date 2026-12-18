"""Exercise the release gates without contacting GitHub or using a real key."""
import importlib.util
import hashlib
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("apt_release.py")
SHA = "a" * 40
TAG = "v0.1.5"


class ReleaseTest(unittest.TestCase):
    def setUp(self):
        self.assertTrue(SCRIPT.is_file(), "Missing APT signing gates")
        spec = importlib.util.spec_from_file_location("release", SCRIPT)
        self.release = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.release)
        self.context = dict(GITHUB_REPOSITORY="vitalyruhl/mergesync", GITHUB_SHA=SHA,
                            GITHUB_REF="refs/tags/" + TAG, GITHUB_REF_PROTECTED="true",
                            GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_RUN_ATTEMPT="1",
                            GITHUB_RUN_ID="42", REVIEWED_SHA=SHA)
        self.run = dict(id=19, head_sha=SHA, event="push", head_branch="main",
                        path=".github/workflows/ci.yml", status="completed", conclusion="success")
        self.jobs = [dict(name="MergeSync / " + os_name, head_sha=SHA, conclusion="success")
                     for os_name in ("ubuntu-24.04", "windows-2025")]
        self.review = dict(user={"login": "vitalyruhl"}, state="approved",
                           environments=[{"name": "apt-production"}])
        self.api = {
            "git/ref/heads/main": {"object": {"type": "commit", "sha": SHA}},
            "git/ref/tags/" + TAG: {"object": {"type": "tag", "sha": "b" * 40}},
            "git/tags/" + "b" * 40: {"object": {"type": "commit", "sha": SHA}},
            "actions/workflows/ci.yml/runs?event=push&branch=main&per_page=1":
                {"workflow_runs": [self.run]},
            "actions/runs/19/jobs": {"jobs": self.jobs},
            "actions/runs/42/approvals": [self.review],
        }

    def gate(self):
        self.release.gate(self.context, self.api.__getitem__, True)

    def test_release_must_match_reviewed_digest(self):
        manifest = "1797537621:101:" + "a" * 64 + ":92:" + "b" * 64
        data = self.release.metadata(manifest)
        digest = hashlib.sha256(data).hexdigest()
        self.assertEqual(self.release.metadata(manifest, digest), data)
        for invalid in ("", "0" * 64, digest + " "):
            with self.assertRaises(ValueError):
                self.release.metadata(manifest, invalid)
        with self.assertRaises(ValueError):
            self.release.metadata(manifest.replace(":101:", ":102:"), digest)

    def test_denials(self):
        self.gate()
        for obj, key, wrong in [
            (self.context, "GITHUB_REPOSITORY", "fork/mergesync"),
            (self.context, "GITHUB_REF", "refs/heads/main"),
            (self.context, "GITHUB_REF", "refs/tags/v1.2.3-rc"),
            (self.context, "GITHUB_REF_PROTECTED", "false"),
            (self.context, "GITHUB_EVENT_NAME", "pull_request"),
            (self.context, "GITHUB_RUN_ATTEMPT", "2"),
            (self.context, "REVIEWED_SHA", "b" * 40),
            (self.api["git/ref/heads/main"]["object"], "sha", "c" * 40),
            (self.api["git/tags/" + "b" * 40]["object"], "sha", "c" * 40),
            (self.run, "event", "pull_request"), (self.run, "head_sha", "b" * 40),
            (self.run, "conclusion", "failure"), (self.run, "status", "queued"),
            (self.jobs[0], "conclusion", "skipped"), (self.jobs[1], "head_sha", "c" * 40),
            (self.review, "state", "rejected"), (self.review, "user", {"login": "other"}),
            (self.review, "environments", [{"name": "other"}]),
            (self.api, "actions/runs/42/approvals", []),
        ]:
            with self.subTest(key=key, wrong=wrong):
                old, obj[key] = obj[key], wrong
                with self.assertRaises(ValueError):
                    self.gate()
                obj[key] = old
        self.jobs.pop()
        with self.assertRaises(ValueError):
            self.gate()

    def test_packages(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pool = root / "pool"
            pool.mkdir()
            control = root / "pkg/DEBIAN/control"
            control.parent.mkdir(parents=True)
            for name in ("mergesync", "mergesync-mcp"):
                control.write_text(f"Package: {name}\nVersion: 0.1.5-1\nArchitecture: amd64\n"
                                   "Maintainer: Test <test@example.invalid>\nDescription: Test\n")
                subprocess.run(["dpkg-deb", "--build", root / "pkg",
                                pool / f"{name}_0.1.5-1_amd64.deb"], check=True)
            manifest = self.release.index(root, TAG)
            self.assertEqual(self.release.metadata(manifest), (root / "Release").read_bytes())
            with self.assertRaises(ValueError):
                self.release.metadata(manifest + "\nOrigin: fake")
            with self.assertRaises(ValueError):
                self.release.index(root, "v0.1.6")
            cli, mcp = sorted(pool.iterdir())
            cli.write_bytes(mcp.read_bytes())
            with self.assertRaises(ValueError):
                self.release.index(root, TAG)


if __name__ == "__main__":
    unittest.main()
