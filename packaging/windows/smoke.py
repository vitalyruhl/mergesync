"""Verify and exercise extracted Windows packages in a disposable local lab."""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read_package(path, expected):
    data = path.read_bytes()
    require(hashlib.sha256(data).hexdigest() == expected.lower(), "ZIP SHA-256 mismatch")
    match = re.fullmatch(fr"mergesync-({build.VERSION})-windows-x86_64\.zip", path.name)
    require(match, "Unexpected Windows package filename")
    version = match[1]
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        files = {}
        for item in archive.infolist():
            require(item.filename == item.orig_filename and item.filename not in files
                    and stat.S_IFMT(item.external_attr >> 16) in (0, stat.S_IFREG),
                    "Unsafe or duplicate ZIP entry")
            files[item.filename] = archive.read(item)
    build.validate(files, legacy=version == "0.3.0")
    return version, files


def extract(package, directory):
    version, files = package
    directory.mkdir()
    for name, data in files.items():
        path = directory / name
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as file:
            file.write(data)
    build.check_programs(directory, version)
    return version


def environment(root):
    git = shutil.which("git.exe")
    require(git, "Git for Windows is required")
    windows = Path(os.environ["SystemRoot"])
    home = root / "home"
    home.mkdir()
    # Limit discovery to the standalone command and a pre-existing, occupied
    # alias name. The optional folder and the host's developer PATH stay out.
    standalone = root / "standalone"
    other = root / "existing"
    standalone.mkdir()
    other.mkdir()
    (other / "ms.exe").write_bytes(b"occupied")
    path = os.pathsep.join(str(p) for p in
                           (standalone, other, Path(git).parent, windows / "System32", windows))
    for tool in ("cargo.exe", "rustc.exe", "mergesync-mcp.exe"):
        require(shutil.which(tool, path=path) is None, "Runtime PATH includes unexpected tools")
    return {
        "SystemRoot": str(windows), "WINDIR": str(windows),
        "COMSPEC": str(windows / "System32" / "cmd.exe"),
        "PATH": path, "PATHEXT": ".EXE;.COM;.BAT;.CMD",
        "HOME": str(home), "USERPROFILE": str(home), "LOCALAPPDATA": str(home / "local"),
        "APPDATA": str(home / "roaming"), "MERGESYNC_HOME": str(root / "profiles"),
        "TEMP": str(root), "TMP": str(root), "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": os.devnull, "GIT_TERMINAL_PROMPT": "0",
    }


def run(program, project, env, *args, messages=b""):
    require(program.name in ("mergesync.exe", "ms.exe", "mergesync-mcp.exe"),
            "Unexpected command in portable smoke test")
    result = subprocess.run([program, *args], cwd=project, env=env, input=messages,
                            capture_output=True, timeout=60)
    # Avoid printing profile data, recipient material or raw MCP traffic.
    require(result.returncode == 0,
            f"{program.name} {args[0] if args else 'session'} failed ({result.returncode})")
    return result.stdout.strip()


def check_commands(package, version, root, env):
    for path, label in (("mergesync.exe", "mergesync"), ("optional/ms.exe", "mergesync"),
                        ("optional/mergesync-mcp.exe", "mergesync-mcp")):
        output = run(package / path, root, env, "--version")
        require(output == f"{label} {version}".encode(), f"Wrong version in {path}")


def mcp(program, version, project, env, status):
    requests = [
        {"id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "windows-package-test", "version": "1"}}},
        {"method": "notifications/initialized"},
        {"id": 2, "method": "tools/list", "params": {}},
        {"id": 3, "method": "tools/call", "params": {"name": "mergesync_status", "arguments": {}}},
    ]
    messages = "".join(json.dumps({"jsonrpc": "2.0", **r}) + "\n" for r in requests)
    output = run(program, project, env, messages=messages.encode())
    replies = [json.loads(line) for line in output.splitlines()]
    require([r["id"] for r in replies] == [1, 2, 3], "MCP response order")
    hello, listing, result = [r["result"] for r in replies]
    names = {t["name"] for t in listing["tools"]}
    require(hello["serverInfo"] == {"name": "mergesync-mcp", "version": version},
            "MCP handshake mismatch")
    require({"mergesync_status", "mergesync_diff"} <= names
            and not names.intersection({"mergesync_pull", "mergesync_sync"}),
            "Expected read-only MCP session")
    require(not result["isError"] and result["structuredContent"] == status,
            "CLI and MCP disagree")


def snapshot(*roots):
    return {path: hashlib.sha256(path.read_bytes()).digest()
            for root in roots for path in root.rglob("*") if path.is_file()}


def exercise(root, env, candidate, version, previous=None):
    # Fresh installations exercise encrypted storage. The upgrade fixture stays
    # signed plaintext throughout and has a deliberate unpublished local edit.
    label = "upgrade" if previous else "fresh"
    mode = "SIGNED_PLAINTEXT" if previous else "SIGNED_ENCRYPTED"
    project = root / label
    archive = root / (label + "-archive")
    archive.mkdir()
    notes = project / "notes"
    notes.mkdir(parents=True)
    (project / ".syncignore").write_bytes(b"*.tmp\n")
    (notes / "sample.md").write_bytes(b"revision one\n")
    (notes / "excluded.tmp").write_bytes(b"keep local\n")
    cli = previous / "mergesync.exe" if previous else root / "standalone" / "mergesync.exe"

    def command(*args):
        return run(cli, project, env, *args)

    def report(*args):
        return json.loads(command(*args, "--json"))

    command("init", "--id", label, "--root", "notes")
    if not previous:
        recipient = report("encryption", "keygen")["recipient"]
        recipients = root / "recipients.txt"
        recipients.write_bytes((recipient + "\n").encode())
        command("encryption", "configure", recipients)
    command("remote", "add", "origin", archive, "--init")
    require(report("sync")["remote"] == "VERIFIED", "Initial publication failed")
    checkpoint = report("signing", "status")
    require(checkpoint["mode"] == mode and checkpoint["revision"] == 1
            and all(checkpoint[k] for k in ("head", "archive", "public_key")), "Wrong checkpoint")
    if previous:
        (notes / "sample.md").write_bytes(b"unpublished edit\n")
        diff = report("diff")
        require(diff["modified"] == ["notes/sample.md"], "Missing unpublished change")
        mcp(previous / "optional/mergesync-mcp.exe", "0.3.0", project, env, report("status"))
    roots = project, archive, Path(env["MERGESYNC_HOME"])
    before = snapshot(*roots)
    cli = candidate / "mergesync.exe"
    require(report("signing", "status") == checkpoint, "Changed signing identity or checkpoint")
    if previous:
        require(report("diff") == diff, "Local changes differ after upgrade")
    status = report("status")
    require(status["remote"] == ("LOCAL_CHANGED" if previous else "UP_TO_DATE")
            and status["mode"] == mode and status["revision"] == status["applied"] == 1
            and status["pending"] == 0 and not status["conflict"], "Unexpected local state")
    mcp(candidate / "optional/mergesync-mcp.exe", version, project, env, status)
    require(snapshot(*roots) == before, "Read-only upgrade checks changed project or client state")
    if previous:
        require(report("sync")["remote"] == "VERIFIED", "Upgraded client could not publish")
        after = report("signing", "status")
        require(after["revision"] == 2 and after["head"] != checkpoint["head"]
                and all(after[k] == checkpoint[k] for k in ("archive", "mode", "public_key", "trusted")),
                "Signing policy changed while publishing")
    restored = root / (label + "-r1")
    command("restore", "--revision", "1", "--to", restored)
    require((restored / "notes/sample.md").read_bytes() == b"revision one\n"
            and not (restored / "notes/excluded.tmp").exists()
            and (notes / "excluded.tmp").read_bytes() == b"keep local\n", "Recovery mismatch")


def check_plaintext_successor(root, env, candidate, previous):
    """A plaintext export retains history fields that 0.3.0 cannot interpret."""
    cli = candidate / "mergesync.exe"
    source, reader = root / "encrypted", root / "converted"
    archive, successor = root / "origin", root / "successor"
    for path in (archive, successor, root / "legacy-state"):
        path.mkdir()
    for project in (source, reader):
        (project / "notes").mkdir(parents=True)
        (project / ".syncignore").write_bytes(b"*.tmp\n")
        run(cli, project, env, "init", "--id", "conversion", "--root", "notes")
    (source / "notes/example.md").write_bytes(b"preserved")
    recipient = json.loads(run(cli, source, env, "encryption", "keygen", "--json"))["recipient"]
    group = root / "conversion-recipients.txt"
    group.write_bytes((recipient + "\n").encode())
    run(cli, source, env, "encryption", "configure", group)
    run(cli, source, env, "remote", "add", "origin", archive, "--init", "--unsigned")
    run(cli, source, env, "sync")
    migrate = ("encryption", "migrate", source, successor)
    review = json.loads(run(cli, reader, env, *migrate, "--dry-run", "--json"))
    require(review["plaintext_exposure"] and review["revision"] == 1, "Unexpected migration")
    run(cli, reader, env, *migrate, "--dangerous-plaintext", "--expect", review["expect"])
    run(cli, reader, env, "restore")
    require((reader / "notes/example.md").read_bytes() == b"preserved", "Migration failed")
    before = snapshot(archive, successor, reader)
    # Use explicit paths and an empty home so a newer profile cannot mask
    # the archive format rejection in the previous reader.
    old = subprocess.run(
        [previous / "mergesync.exe", "status", "--project", reader, "--state",
         root / "legacy-state", "--target", successor, "--id", "conversion", "--root", "notes"],
        cwd=reader, env={**env, "MERGESYNC_HOME": str(root / "legacy-home")},
        input=b"", capture_output=True, timeout=60,
    )
    require(old.returncode == 1 and b"INVALID_HISTORY" in old.stderr,
            "Expected 0.3.0 to reject migrated plaintext history")
    require(snapshot(archive, successor, reader) == before, "Downgrade check changed files")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("zip", type=Path)
    parser.add_argument("--sha256", required=True, help="Trusted SHA-256 for the candidate ZIP")
    parser.add_argument("--previous-zip", type=Path, help="Original v0.3.0 release ZIP")
    parser.add_argument("--previous-sha256", help="Trusted SHA-256 for the previous ZIP")
    args = parser.parse_args()
    if bool(args.previous_zip) != bool(args.previous_sha256):
        parser.error("Provide both previous ZIP and previous SHA-256")
    with tempfile.TemporaryDirectory(prefix="mergesync-windows-") as scratch:
        root = Path(scratch)
        candidate = root / "candidate"
        version = extract(read_package(args.zip, args.sha256), candidate)
        env = environment(root)
        check_commands(candidate, version, root, env)
        standalone = root / "standalone/mergesync.exe"
        shutil.copyfile(candidate / "mergesync.exe", standalone)
        require(shutil.which("mergesync.exe", path=env["PATH"]) == str(standalone), "CLI shadowed")
        exercise(root, env, candidate, version)
        standalone.unlink()
        require(shutil.which("ms.exe", path=env["PATH"]) == str(root / "existing/ms.exe")
                and (root / "existing/ms.exe").read_bytes() == b"occupied", "Alias collision")
        print(f"Windows {version} verified, including CLI-only use, alias, MCP and encrypted recovery")
        if args.previous_zip:
            previous = root / "previous"
            old = extract(read_package(args.previous_zip, args.previous_sha256), previous)
            require(old == "0.3.0", "Expected a v0.3.0 upgrade baseline")
            check_commands(previous, old, root, env)
            exercise(root, env, candidate, version, previous)
            print(f"Signed plaintext upgrade {old} to {version} preserved r1 and published r2")
            check_plaintext_successor(root, env, candidate, previous)
            print(f"Verified that {old} rejects migrated plaintext history")


if __name__ == "__main__":
    main()
