"""Collect notices for the locked native Cargo build, without a network fallback."""
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import tomllib


# The Debian builder may package an older tag using today's packaging tools.
ROOT = Path.cwd()
SOURCES = Path(__file__).resolve().with_name("notice-sources")
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
NOTICE = re.compile(r"^(LICENSE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)", re.I)


def locked_checksums():
    packages = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]
    return {(p["name"], p["version"]): p["checksum"]
            for p in packages if p.get("source") == REGISTRY}


def read_sources():
    return json.loads((SOURCES / "manifest.json").read_text(encoding="utf-8"))


def dependencies():
    def run(*args):
        return subprocess.check_output(args, cwd=ROOT, encoding="utf-8")

    host = next(line.split()[1] for line in run("rustc", "-vV").splitlines()
                if line.startswith("host: "))
    tree = run("cargo", "tree", "--offline", "--locked", "--target", host, "--all-features",
               "--edges", "normal,build", "--prefix", "none", "--format", "{p}")
    used = {tuple(line.split()[:2]) for line in tree.splitlines()}
    metadata = json.loads(run("cargo", "metadata", "--offline", "--locked", "--all-features",
                              "--format-version", "1", "--filter-platform", host))
    selected = []
    for package in metadata["packages"]:
        key = (package["name"], "v" + package["version"])
        if key in used:
            used.remove(key)
            if package["source"]:
                selected.append(package)
    if used or not selected:
        raise ValueError(f"Unresolved Cargo dependency graph: {sorted(used)}")
    return selected


def reviewed_texts(package, lock, sources):
    name, version = package["name"], package["version"]
    entry = next((p for p in sources["packages"] if (p["name"], p["version"]) == (name, version)), None)
    if not entry or not entry["files"] or package["source"] != REGISTRY:
        raise ValueError(f"Review missing license for {name} {version}")
    if lock.get((name, version)) != entry["checksum"]:
        raise ValueError(f"Review package checksum for {name} {version}")

    files = {}
    notice = [f"{name} {version}", f"Crate SHA-256: {entry['checksum']}"]
    if "notice" in entry:
        notice.append(entry["notice"])
    for filename in entry["files"]:
        item = sources["files"][filename]
        path = SOURCES / filename
        if not path.resolve(strict=True).is_relative_to(SOURCES) or not NOTICE.match(path.name):
            raise ValueError(f"Unexpected notice path for {name} {version}")
        data = path.read_bytes()
        if not data or hashlib.sha256(data).hexdigest() != item["sha256"]:
            raise ValueError(f"Review notice digest for {filename}")
        files[path.name] = data
        notice.append(f"{path.name}: {item['url']}")
    files["NOTICE-source.txt"] = ("\n".join(notice) + "\n").encode()
    return files


def collect(output, packages, lock, sources):
    # Finish the complete review before creating any package directories.
    payload = {}
    for package in packages:
        folder = Path(package["manifest_path"]).parent
        files = {p.name: p.read_bytes() for p in folder.iterdir()
                 if NOTICE.match(p.name) and not p.is_symlink() and p.is_file()}
        if not files:
            files = reviewed_texts(package, lock, sources)
        key = f"{package['name']}-{package['version']}"
        if key in payload or not all(files.values()):
            raise ValueError(f"Duplicate package or empty notice: {key}")
        payload[key] = files
    output.mkdir()
    for key, files in sorted(payload.items()):
        directory = output / key
        directory.mkdir()
        for filename, data in files.items():
            (directory / filename).write_bytes(data)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Usage: notices.py NEW_OUTPUT_DIRECTORY")
    packages = dependencies()
    collect(Path(sys.argv[1]), packages, locked_checksums(), read_sources())
    print(f"Collected notices for {len(packages)} dependencies.")
