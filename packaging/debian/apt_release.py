"""Gates and deterministic Release metadata for the flat amd64 APT archive."""
from email.utils import formatdate
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def github(path):
    result = subprocess.check_output(["gh", "api", "repos/vitalyruhl/mergesync/" + path])
    return json.loads(result)


def require_approval(env, api):
    reviews = api(f"actions/runs/{env['GITHUB_RUN_ID']}/approvals")
    decisions = [r for r in reviews if any(e["name"] == "apt-production" for e in r["environments"])]
    require(len(decisions) == 1 and decisions[0]["state"] == "approved"
            and decisions[0]["user"]["login"] == "vitalyruhl",
            "Missing unambiguous owner approval for apt-production")


def gate(env, api, approval):
    sha, ref = env["GITHUB_SHA"], env["GITHUB_REF"]
    require(env["GITHUB_REPOSITORY"] == "vitalyruhl/mergesync"
            and env["GITHUB_EVENT_NAME"] == "workflow_dispatch"
            and env["GITHUB_RUN_ATTEMPT"] == "1", "Unexpected dispatch context")
    require(re.fullmatch(r"refs/tags/v[0-9]+\.[0-9]+\.[0-9]+", ref)
            and env["GITHUB_REF_PROTECTED"] == "true", "Expected protected release tag")
    require(re.fullmatch("[a-f0-9]{40}", sha) and sha == env["REVIEWED_SHA"],
            "Dispatch must match the reviewed commit")
    target = api("git/ref/" + ref.removeprefix("refs/"))["object"]
    if target["type"] == "tag":
        target = api("git/tags/" + target["sha"])["object"]
    require(target["type"] == "commit" and target["sha"] == sha
            and api("git/ref/heads/main")["object"]["sha"] == sha, "Tag or main moved")
    runs = api("actions/workflows/ci.yml/runs?event=push&branch=main&per_page=1")
    run, = runs["workflow_runs"]
    require(run["path"] == ".github/workflows/ci.yml" and run["event"] == "push"
            and run["head_branch"] == "main" and run["head_sha"] == sha
            and run["status"] == "completed" and run["conclusion"] == "success",
            "Latest main push CI did not pass for this commit")
    jobs = api(f"actions/runs/{run['id']}/jobs")["jobs"]
    passed = {j["name"] for j in jobs if j["head_sha"] == sha and j["conclusion"] == "success"}
    require({"MergeSync / ubuntu-24.04", "MergeSync / windows-2025"} <= passed,
            "Missing required CI job")
    if approval:
        require_approval(env, api)
    print(f"Checked {ref} at {sha}, CI run {run['id']}")


def metadata(manifest, expected_digest=None):
    # Only numbers and digests cross into the signer. No arbitrary signing input.
    require(re.fullmatch(r"[0-9]{10}(:[1-9][0-9]{0,7}:[0-9a-f]{64}){2}", manifest),
            "Invalid package index manifest")
    timestamp, size, digest, gz_size, gz_digest = manifest.split(":")
    date = formatdate(int(timestamp), usegmt=True)
    data = (f"Origin: thor-applications\nDate: {date}\nArchitectures: amd64\nSHA256:\n"
            f" {digest} {size} Packages\n {gz_digest} {gz_size} Packages.gz\n").encode()
    if expected_digest is not None:
        require(hashlib.sha256(data).hexdigest() == expected_digest, "Release digest mismatch")
    return data


def index(root, tag):
    require(re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag), "Unexpected version")
    version = tag[1:] + "-1"
    pool = root / "pool"
    packages = {f"{name}_{version}_amd64.deb": name for name in ("mergesync", "mergesync-mcp")}
    require(not pool.is_symlink() and {p.name for p in pool.iterdir()} == set(packages),
            "Missing or unexpected Debian package")
    for filename, name in packages.items():
        path = pool / filename
        require(path.is_file() and not path.is_symlink(), "Invalid package file")
        for field, expected in (("Package", name), ("Version", version), ("Architecture", "amd64")):
            value = subprocess.check_output(["dpkg-deb", "-f", path, field], text=True)
            require(value.strip() == expected, f"Wrong {field} in {filename}")
    raw = subprocess.check_output(["apt-ftparchive", "packages", "pool"], cwd=root)
    require(raw.count(b"\nFilename: pool/") == 2, "Incomplete package index")
    manifest = str(int(time.time()))
    for name, data in (("Packages", raw), ("Packages.gz", gzip.compress(raw, mtime=0))):
        (root / name).write_bytes(data)
        manifest += f":{len(data)}:{hashlib.sha256(data).hexdigest()}"
    (root / "Release").write_bytes(metadata(manifest))
    return manifest


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["preflight"] | ["approve"]:
            gate(os.environ, github, sys.argv[1] == "approve")
        case ["index", directory]:
            root = Path(directory)
            value = index(root, os.environ["GITHUB_REF"].removeprefix("refs/tags/"))
            with open(os.environ["GITHUB_OUTPUT"], "a") as output:
                print("manifest=" + value, file=output)
                print("digest=" + hashlib.sha256((root / "Release").read_bytes()).hexdigest(), file=output)
        case ["render"]:
            sys.stdout.buffer.write(metadata(os.environ["INDEX_MANIFEST"], os.environ["RELEASE_SHA256"]))
        case _:
            sys.exit("Unknown APT workflow command or missing arguments")
