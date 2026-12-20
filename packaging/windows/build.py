"""Assemble the Windows x64 review ZIP from an existing, trusted release build."""
import argparse
import ctypes
import hashlib
import io
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import tomllib
import zipfile


ROOT = Path(__file__).resolve().parents[2]
VERSION = r"[0-9]+\.[0-9]+\.[0-9]+(?:-(?:dev|beta|rc)\.[0-9]+)?"
PROGRAMS = {
    "mergesync.exe": "MergeSync",
    "mergesync-approval.exe": "MergeSync approval helper",
    "optional/mergesync-mcp.exe": "MergeSync MCP server",
    "optional/ms.exe": "MergeSync CLI alias",
}
# The binary distribution has a narrower scope than the source tree. Never
# copy an entire checkout, build output directory or local docs folder.
BASE_FILES = frozenset("""
    LICENSE README.md Versions.md contribution.md llms.txt
    .github/CONTRIBUTING.md config/selection.json
    docs/build.md docs/exchange.md docs/installation.md docs/mcp.md
    docs/permissions.md docs/settings.md docs/status.md
    docs/assets/mark-dark.svg docs/assets/mark-light.svg docs/assets/mergesync.ico
    docs/assets/social-preview.png docs/assets/wordmark-dark.svg docs/assets/wordmark-light.svg
    docs/workflows/access.md docs/workflows/encrypted.md
    docs/workflows/insecure.md docs/workflows/signed.md
""".split())
PUBLIC_FILES = BASE_FILES | {
    "docs/connectors.md", "docs/coverage.md", "docs/workflows/protection-changes.md",
}
NOTICE = re.compile(
    r"licenses/[a-z0-9][a-z0-9_.+-]*/(?:LICENSE|COPYING|NOTICE|COPYRIGHT|UNLICENSE)"
    r"(?:[-_][a-z0-9+_-]+(?:\.[0-9][a-z0-9+_-]*)*)?(?:\.(?:txt|md|rst))?",
    re.IGNORECASE | re.ASCII,
)


def project_version():
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    version = manifest["package"]["version"]
    locked = [p["version"] for p in lock["package"] if p["name"] == "mergesync"]
    if not re.fullmatch(VERSION, version) or locked != [version]:
        raise ValueError("Check Cargo.toml and Cargo.lock versions")
    return version


def check_architecture(data):
    offset = int.from_bytes(data[60:64], "little")
    if (data[:2] != b"MZ" or data[offset:offset + 6] != b"PE\0\0\x64\x86"
            or data[offset + 24:offset + 26] != b"\x0b\x02"):
        raise ValueError("Expected Windows x64 PE32+ executable")


def version_strings(path):
    # Read the version resource as data, including for the dormant helper.
    api = ctypes.windll.version
    name = str(path)
    size = api.GetFileVersionInfoSizeW(name, None)
    data = ctypes.create_string_buffer(size)
    if not size or not api.GetFileVersionInfoW(name, 0, size, data):
        raise ValueError(f"Missing version resource in {path.name}")

    def query(field):
        address = ctypes.c_void_p()
        length = ctypes.c_uint()
        if not api.VerQueryValueW(data, field, ctypes.byref(address), ctypes.byref(length)):
            raise ValueError(f"Missing version field in {path.name}")
        return address, length.value

    address, size = query(r"\VarFileInfo\Translation")
    if size != 4:
        raise ValueError(f"Unexpected version translation in {path.name}")
    language, page = struct.unpack("<HH", ctypes.string_at(address, 4))
    result = {}
    for key in ("ProductName", "ProductVersion", "FileVersion", "FileDescription"):
        address, size = query(fr"\StringFileInfo\{language:04x}{page:04x}\{key}")
        result[key] = ctypes.wstring_at(address, size).rstrip("\0")
    return result


def check_version(name, version, fields):
    if fields != dict(ProductName="MergeSync", ProductVersion=version, FileVersion=version,
                      FileDescription=PROGRAMS[name]):
        raise ValueError(f"Incorrect version or program role in {name}")


def check_programs(directory, version, flat=False):
    for name in PROGRAMS:
        path = directory / (Path(name).name if flat else name)
        check_architecture(path.read_bytes())
        check_version(name, version, version_strings(path))


def read_input(path):
    if path.resolve(strict=True) != path.absolute() or not path.is_file():
        raise ValueError("Expected a regular package input without links")
    return path.read_bytes()


def collect(binaries, notices):
    files = {name: read_input(ROOT / name) for name in PUBLIC_FILES}
    for name in PROGRAMS:
        files[name] = read_input(binaries / Path(name).name)
    for folder in notices.iterdir():
        if not folder.is_dir() or folder.resolve() != folder.absolute():
            raise ValueError("Expected a dependency notice directory")
        paths = list(folder.iterdir())
        if not paths:
            raise ValueError("Empty dependency notice directory")
        for path in paths:
            files[f"licenses/{folder.name}/{path.name}"] = read_input(path)
    return files


def validate(files, legacy=False):
    required = (BASE_FILES if legacy else PUBLIC_FILES) | PROGRAMS.keys()
    extra = files.keys() - required
    if not required <= files.keys() or not extra or len({p.casefold() for p in files}) != len(files):
        raise ValueError("Missing or duplicate package entries")
    for name in extra:
        if (not NOTICE.fullmatch(name) or b"\0" in files[name] or not files[name].decode().strip() or any(
                part.endswith(".") or re.fullmatch(
                    r"(?i)(?:aux|con|prn|nul|com[0-9]|lpt[0-9])", part.split(".")[0])
                for part in name.split("/"))):
            raise ValueError("Unexpected package entry")

    local = [str(ROOT)] + [os.getenv(key) for key in
                           ("USERPROFILE", "CARGO_HOME", "RUSTUP_HOME", "CARGO_TARGET_DIR")]
    prefixes = [s.lower().replace("\\", "/").encode() for s in local if s and len(s) > 3]
    for name, data in files.items():
        # Inspect ordinary strings and Windows UTF-16LE paths. Public docs
        # intentionally contain example drive paths, unlike remapped programs.
        text = data.replace(b"\0", b"").lower().replace(b"\\", b"/")
        if (not data or any(path in text for path in prefixes)
                or re.search(rb"/(?:home|users)/[a-z0-9_.-]+/", text)
                or (name in PROGRAMS and re.search(rb"[a-z]:/[a-z0-9 _.+-]+/", text))
                or re.search(rb"age-secret-key-(?:pq-)?1[a-z0-9]{32,}", text)
                or (name not in PROGRAMS and re.search(rb"-----begin [a-z0-9 ]*private key-----", text))):
            raise ValueError(f"Review empty file, key material or local build paths in {name}")


def zip_bytes(files):
    validate(files)
    result = io.BytesIO()
    with zipfile.ZipFile(result, "w") as archive:
        for name, data in sorted(files.items()):
            entry = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = (0o100755 if name in PROGRAMS else 0o100644) << 16
            archive.writestr(entry, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    return result.getvalue()


def write_package(files, version, output):
    if not re.fullmatch(VERSION, version):
        raise ValueError("Invalid package version")
    archive = zip_bytes(files)
    output.mkdir(parents=True, exist_ok=False)
    path = output / f"mergesync-{version}-windows-x86_64.zip"
    with path.open("xb") as target:
        target.write(archive)
    digest = hashlib.sha256(archive).hexdigest()
    if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        raise ValueError("Package readback failed")
    with (output / "SHA256SUMS.txt").open("xb") as manifest:
        manifest.write(f"{digest}  {path.name}\n".encode("ascii"))
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path, help="Cargo release directory with all features")
    parser.add_argument("output", type=Path, help="New directory for the ZIP and SHA256SUMS.txt")
    args = parser.parse_args()
    version = project_version()
    check_programs(args.binaries, version, flat=True)
    with tempfile.TemporaryDirectory(prefix="mergesync-notices-") as temp:
        # TEMP can contain an 8.3 alias. Normalize only our own scratch root,
        # leaving the link checks on every supplied package input intact.
        notices = Path(temp).resolve(strict=True) / "licenses"
        subprocess.run(
            [sys.executable, "-IB", "packaging/notices.py", notices], check=True, cwd=ROOT,
            env={**os.environ, "CARGO_NET_OFFLINE": "true"},
        )
        files = collect(args.binaries, notices)
    bundle = write_package(files, version, args.output)
    print((bundle.parent / "SHA256SUMS.txt").read_text(encoding="ascii").strip())


if __name__ == "__main__":
    main()
