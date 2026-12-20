"""Black-box storage lifecycle. Use only disposable, empty test directories."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

CLI = "mergesync"
MCP = "mergesync-mcp"
DATA = "notes/file.md"


def check(condition, message):
    if not condition:
        raise RuntimeError(message)


def command(*args, error=None, stdin=None, program=CLI, tty=False):
    cmd = [program, *map(str, args)]
    if tty:
        import shlex
        cmd = ["script", "-qec", shlex.join(cmd), "/dev/null"]
    p = subprocess.run(cmd, input=stdin or "", text=True, capture_output=True, timeout=60)
    if error:
        check(p.returncode == 1 and error in p.stderr, f"Expected {error}, got {p.stderr}")
    else:
        check(p.returncode == 0, f"{program} {args[0]} exited {p.returncode} {p.stderr}")
    return p.stdout.strip()


def session(version, calls, *flags):
    requests = [
        {"id": 0, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "storage-test", "version": "1"}}},
        {"method": "notifications/initialized"},
    ]
    for n, (name, args) in enumerate(calls, 1):
        requests.append({"id": n, "method": "tools/call",
                         "params": {"name": name, "arguments": args}})
    payload = "".join(json.dumps(dict(r, jsonrpc="2.0")) + "\n" for r in requests)
    replies = [json.loads(line) for line in command(
        *flags, program=MCP, stdin=payload).splitlines()]
    check(replies[0]["result"]["serverInfo"]["version"] == version, "MCP handshake")
    check([r["id"] for r in replies] == list(range(len(calls) + 1)), "MCP responses")
    return replies[1:]


def rpc(version):
    calls = [("mergesync_remote_" + op, {}) for op in ("switch", "migrate", "reseed")]
    calls.extend([("mergesync_sync", {"force": True}), ("mergesync_status", {})])
    replies = session(version, calls, "--allow-sync")
    for r in replies[:-1]:
        check(r["error"]["code"] == -32602, "MCP accepted a CLI-only operation")
    check("structuredContent" in replies[-1]["result"], "MCP status failed")


def inspect_history(version, protected=False):
    content = [("mergesync_read_file", {"revision": 1, "path": DATA}),
               ("mergesync_inspect", {"revision": 1})]
    if protected:
        for response in session(version, content, "--allow-inspection"):
            check(response["error"]["code"] == -32602, "protected content exposed")
        return
    history = json.loads(command("history", "--last", "2", "weeks", "--json"))
    check([r["revision"] for r in history] == [3, 2, 1], "CLI history after migration")
    check(all(r["captured_at"].endswith("Z") and r["published_at"].endswith("Z")
              for r in history), "missing UTC timestamps")
    calls = [("mergesync_history", {"last": "3 hours", "time_field": "published_at"}),
             ("mergesync_compare", {"from": 1, "to": 3}),
             ("mergesync_revision", {"revision": 3}),
             ("mergesync_saves", {})]
    values = [r["result"]["structuredContent"] for r in
              session(version, calls + content, "--allow-inspection")]
    check(values[0]["entries"] == history, "MCP and CLI disagree")
    for detail in values[1:3]:
        check(detail["changes"]["modified"] == [DATA], "peer change missing")
    rule = values[3]["rules"][0]
    check(rule["last_automatic"]["status"] == "SAVED" and "destination" not in rule,
          "local save summary")
    check(values[4]["content"] == "first", "wrong historical file")
    folder = Path(values[5]["path"]).resolve()
    check(folder.parent == Path(tempfile.gettempdir()).resolve()
          and folder.name.startswith("mergesync-"), "unexpected inspection path")
    try:
        check((folder / DATA).read_bytes() == b"first", "wrong inspection copy")
    finally:
        shutil.rmtree(folder)


def hashes(folder):
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.iterdir()
            if not p.name.startswith(".upload-")}


def project(root, name, target=None):
    work = root / name
    work.mkdir()
    os.chdir(work)
    Path(".git").mkdir()
    Path("notes").mkdir()
    Path(".syncignore").write_bytes(b"*.tmp\n")
    command("init", "--id", "lab", "--root", "notes",
            *(["--target", target] if target else []))


def review(op, dst):
    response = command("remote", op, "origin", dst, "--dry-run", "--json")
    return json.loads(response)["expect"]


def cutover(op, dst, token, **options):
    flag = ["--dangerous-reseed"] if op == "reseed" else []
    command("remote", op, "origin", dst, *flag, "--expect", token, **options)


def wait_for(path):
    for _ in range(300):
        if path.exists():
            return
        time.sleep(0.1)
    raise RuntimeError(f"Timeout waiting for {path.name}")


def interrupt(root, dst, token):
    # A file size limit kills only this writer while it uploads the large bundle.
    cmd = [CLI, "remote", "migrate", "origin", str(dst), "--expect", token]
    p = subprocess.run(["bash", "-c", 'ulimit -c 0; ulimit -f 256; exec "$@"', "lab", *cmd],
                       capture_output=True, timeout=60)
    check(p.returncode != 0 and not (dst / "mergesync.json").exists(), "partial copy")
    check(any(dst.glob(".upload-*.tmp")), "did not interrupt a real upload")
    command("sync", error="MIGRATION_PENDING")
    print("Interrupted SMB upload. Ordinary sync is fenced.", flush=True)

    # Pause the next writer at the first independent restore, after marker publication.
    hook = root / "git"
    hook.write_text("""#!/bin/sh
if [ -f /share/new/mergesync.json ]; then
    touch /lab/ready
    while [ ! -e /lab/resume ]; do sleep 0.1; done
fi
exec /usr/bin/git "$@"
""")
    hook.chmod(0o700)
    env = dict(os.environ, PATH=str(root) + ":" + os.environ["PATH"])
    with subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL) as child:
        try:
            wait_for(root / "ready")
            wait_for(root / "offline")
        finally:
            child.kill()
            (root / "resume").touch()
        check(child.wait(timeout=10) != 0, "activation escaped the barrier")
    (root / "stopped").touch()
    wait_for(root / "online")
    check("/share/old" in command("remote", "list"), "binding changed during outage")
    command("sync", error="MIGRATION_PENDING")
    print("Previous binding survived the outage before activation.", flush=True)


def phase(name, root, share, smb):
    os.environ["MERGESYNC_HOME"] = str(root / "home")
    work = root / "work"
    old, new, seed, fork = (share / d for d in ("old", "new", "seed", "fork"))
    version = command("--version").split()[1]
    check(command("--version", program=MCP) == f"{MCP} {version}", "version mismatch")
    print(f"{name} CLI and MCP {version}", flush=True)
    data = Path(DATA)
    if name == "publish":
        for path in (old, new, seed, fork):
            path.mkdir()
        project(root, "fork")
        data.write_bytes(b"divergent")
        command("remote", "add", "origin", fork, "--init", "--unsigned")
        command("sync")
        project(root, "work")
        data.write_bytes(b"first")
        if smb:
            Path("notes/sample.bin").write_bytes(os.urandom(1024 * 1024))
        command("remote", "add", "origin", old, "--init", "--unsigned")
        command("save", "notes", root / "copies", "--always")
        command("sync")
        check([p.read_bytes() for p in (root / "copies").glob("*/file.md")] == [b"first"],
              "initial local save")
        rpc(version)
    elif name == "receive":
        project(root, "work", old)
        command("restore")
        check(data.read_bytes() == b"first", "initial restore")
        command("remote", "switch", "origin", fork, "--dry-run", error="DIVERGED_HISTORY")
        rpc(version)
    elif name == "move":
        os.chdir(work)
        stale = review("migrate", new)
        data.write_bytes(b"second")
        command("sync")
        cutover("migrate", new, stale, error="TARGET_CHANGED")
        check(not list(new.iterdir()), "stale confirmation wrote destination")
        before = hashes(old)
        token = review("migrate", new)
        if smb:
            interrupt(root, new, token)
        cutover("migrate", new, token)
        check(hashes(old) == hashes(new) == before, "committed objects differ")
    elif name == "switch":
        os.chdir(work)
        before = hashes(old)
        if smb:
            command("config", "set", "require_UAC", "true", tty=True)
            inspect_history(version, protected=True)
            command("restore", "--temp", error="AUTHORIZATION_REQUIRED")
            command("save", "notes", root / "blocked", "--always", error="AUTHORIZATION_REQUIRED")
            check(not (root / "blocked").exists(), "unapproved local save")
        token = review("switch", new)
        if smb:
            cutover("switch", new, token, error="AUTHORIZATION_REQUIRED")
            check("/share/old" in command("remote", "list"), "unapproved switch")
        cutover("switch", new, token, tty=smb)
        command("pull")
        check(data.read_bytes() == b"second", "peer missed migration tip")
        data.write_bytes(b"third")
        command("sync")
        check((new / "0000000000000003.json").exists() and hashes(old) == before,
              "write did not land exclusively at new target")
        project(root, "stale", new)
        command("pull")
    elif name == "advance":
        os.chdir(work)
        before = hashes(new)
        inspect_history(version)
        check(hashes(new) == before, "history reads changed shared contents")
        review_dir = root / "inspection"
        report = json.loads(command("restore", "--to", review_dir, "--revision", "1", "--json"))
        check(Path(report["path"]) == review_dir and (review_dir / DATA).read_bytes() == b"first",
              "historical inspection")
        check(data.read_bytes() == b"second", "inspection changed the active client")
        command("pull")
        check(data.read_bytes() == b"third", "missed peer write")
        check(sorted(p.read_bytes() for p in (root / "copies").glob("*/file.md")) ==
              [b"first", b"second", b"third"], "missing or duplicated local saves")
        data.write_bytes(b"winner")
        command("sync")
    elif name == "conflict":
        os.chdir(work)
        data.write_bytes(b"peer edit")
        before = hashes(new)
        command("sync", error="CONFLICT")
        check(data.read_bytes() == b"peer edit" and before == hashes(new), "conflict data loss")
        command("remote", "reseed", "origin", seed, "--dry-run", error="PENDING_WORK")
    elif name == "recover":
        os.chdir(work)
        data.write_bytes(b"authoritative")
        before = hashes(new)
        token = review("reseed", seed)
        cutover("reseed", seed, token)
        check(hashes(new) == before and len(hashes(seed)) == 3, "reseed changed history")
        print("Recovered selection", hashes(Path("notes")))
    elif name == "verify":
        os.chdir(root / "stale")
        command("remote", "switch", "origin", seed, "--dry-run", error="DIVERGED_HISTORY")
        project(root, "fresh", seed)
        command("restore")
        check(data.read_bytes() == b"authoritative", "fresh restore")
        check((work / DATA).read_bytes() == b"peer edit", "stale peer edit lost")
        print("Fresh restore", hashes(Path("notes")))
        rpc(version)
    else:
        raise ValueError(name)
    if name in ("recover", "verify"):
        (root / "hashes.json").write_text(json.dumps(hashes(Path("notes")), sort_keys=True))


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--container":
        phase(sys.argv[2], Path("/lab"), Path("/share"), True)
    elif len(sys.argv) == 2:
        os.environ["PATH"] = str(Path(sys.argv[1]).resolve()) + os.pathsep + os.environ["PATH"]
        start = Path.cwd()
        with tempfile.TemporaryDirectory() as tmp:
            lab = Path(tmp).resolve()
            for sub in ("a", "b", "share"):
                (lab / sub).mkdir()
            try:
                for i, step in enumerate(("publish", "receive", "move", "switch",
                                          "advance", "conflict", "recover", "verify")):
                    phase(step, lab / ("b" if i % 2 else "a"), lab / "share", False)
                check((lab / "a/hashes.json").read_bytes() == (lab / "b/hashes.json").read_bytes(),
                      "restore hashes differ")
            finally:
                os.chdir(start)
    else:
        sys.exit("Pass the directory containing the CLI and MCP binaries")
