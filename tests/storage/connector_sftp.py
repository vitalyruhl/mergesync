#!/usr/bin/python3 -IB
"""Disposable stdio SFTP storage worker and black-box tests. See connector_sftp.md."""

import hashlib
import io
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import unittest
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, nullcontext


MARKER = "mergesync.json"
FIRST = "0000000000000001.json"
SECOND = "0000000000000002.json"
AGE = b"age-encryption.org/v1\n"
AREAS = ("backup", "shared")
SERVER = (Path("C:/Windows/System32/OpenSSH/sftp-server.exe") if os.name == "nt"
          else Path("/usr/lib/openssh/sftp-server"))
OBJECT = re.compile(r"(?:[0-9]{16}\.json|[0-9a-f]{64}\.bundle)")
FIELDS = {"version", "job", "attempt", "target", "purpose", "role", "hook", "timeout_ms", "handle",
          "action", "name", "sha256", "predecessor"}
DONE = ".complete"
MAX_NAMES = 1024
LIMIT = 8 * 1024 * 1024
BLOCK = 32768


def digest(body):
    return hashlib.sha256(body).hexdigest()


def number(n):
    return n.to_bytes(4, "big")


def string(data):
    return number(len(data)) + data


def take(stream, size):
    if size > 1024 * 1024:
        raise OSError("Oversize SFTP packet")
    data = stream.read(size)
    if len(data) != size:
        raise OSError("Truncated SFTP packet")
    return data


def integer(stream):
    return int.from_bytes(take(stream, 4), "big")


def blob(stream):
    return take(stream, integer(stream))


class Sftp:
    """Only the SFTP v3 operations needed by this fixture. One request in flight."""

    def __init__(self, process):
        self.process = process
        self.serial = 0
        version = self.packet(b"\x01" + number(3))
        if take(version, 1) != b"\x02" or integer(version) != 3:
            raise OSError("Expected SFTP v3")

    def packet(self, data):
        self.process.stdin.write(string(data))
        self.process.stdin.flush()
        return io.BytesIO(blob(self.process.stdout))

    def command(self, operation, payload, expected=101):
        self.serial += 1
        reply = self.packet(bytes([operation]) + number(self.serial) + payload)
        kind = take(reply, 1)[0]
        if integer(reply) != self.serial:
            raise OSError("Unmatched SFTP response")
        if kind == 101:  # STATUS
            code = integer(reply)
            if (code == 0 and expected == 101) or (code == 1 and operation in (5, 12)):
                return None  # OK, or EOF for READ / READDIR
            raise OSError(f"SFTP operation {operation} returned {code}")
        if kind != expected:
            raise OSError("Unexpected SFTP response")
        return reply

    @contextmanager
    def handle(self, name=None, *, write=False):
        if name is None:
            reply = self.command(11, string(b"."), 102)  # OPENDIR
        else:
            flags = (2 | 8 | 32) if write else 1  # WRITE | CREAT | EXCL, or READ
            reply = self.command(3, string(name.encode()) + number(flags) + number(0), 102)
        handle = string(blob(reply))
        try:
            yield handle
        finally:
            if self.process.poll() is None:
                self.command(4, handle)  # CLOSE

    def names(self):
        names = set()
        with self.handle() as handle:
            while page := self.command(12, handle, 104):  # READDIR -> NAME
                for _ in range(integer(page)):
                    name = blob(page).decode("ascii")
                    blob(page)  # longname
                    flags = integer(page)
                    for flag, size in ((1, 8), (2, 8), (4, 4), (8, 8)):
                        if flags & flag:
                            take(page, size)
                    if flags & 0x80000000:
                        for _ in range(integer(page)):
                            blob(page)
                            blob(page)
                    if name not in (".", ".."):
                        names.add(name)
                    if len(names) > MAX_NAMES:
                        raise OSError("Fixture too large")
        return names

    def read(self, name):
        data = bytearray()
        with self.handle(name) as handle:
            while True:
                payload = handle + len(data).to_bytes(8, "big") + number(BLOCK)
                reply = self.command(5, payload, 103)  # READ -> DATA
                if reply is None:
                    return bytes(data)
                block = blob(reply)
                if not block or len(data) + len(block) > LIMIT:
                    raise OSError("Invalid SFTP read")
                data.extend(block)

    def create(self, name, data):
        with self.handle(name, write=True) as handle:
            for offset in range(0, len(data), BLOCK):
                block = data[offset:offset + BLOCK]
                self.command(6, handle + offset.to_bytes(8, "big") + string(block))


@contextmanager
def server(directory):
    # Direct server over pipes, equivalent to sftp -D. No SSH login or listener.
    command = [SERVER, "-p", "open,close,read,write,opendir,readdir"]
    # Windows OpenSSH requires PROGRAMDATA even in stdio mode.
    env = {"PROGRAMDATA": str(directory.parent)} if os.name == "nt" else {}
    flags = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
    with subprocess.Popen(command, cwd=directory, env=env, creationflags=flags, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as process:
        try:
            yield Sftp(process)
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                raise


@contextmanager
def writer_lock(target):
    # All local workers share the tools directory. Closing releases the OS lock.
    with Path(__file__).with_name(target + ".lock").open("a+b") as lock:
        if os.name == "nt":
            import msvcrt
            lock.seek(0)
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def published(names, name):
    return name in names and (name == MARKER or name + DONE in names)


def transfer(request, body):
    target, hook = request.get("target"), request.get("hook")
    denied = {"status": "denied"}, b""
    pending = {"status": "retryable"}, b""
    completed = {"status": "completed"}
    if (request.keys() - FIELDS or type(request.get("version")) is not int or request["version"] != 1
            or request.get("role") != "storage"
            or target not in AREAS or request.get("purpose") != target or not request.get("job")
            or any(type(request.get(k)) is not int or not 0 < request[k] < 2**64
                   for k in ("attempt", "timeout_ms"))
            or any(not isinstance(v, str) for k, v in request.items()
                   if k not in ("version", "attempt", "timeout_ms"))):
        return denied
    action, name = request.get("action"), request.get("name")
    if action != "write_new" and (body or "sha256" in request or "predecessor" in request):
        return denied
    if hook == "describe" and action is None and name is None:
        return {"status": "capabilities", "capabilities": [
            "inventory", "read", "write_new", "readback", "conditional_publish"]}, b""
    if hook != "transfer" or action not in ("inventory", "read", "write_new"):
        return denied
    if action == "inventory" and name is not None:
        return denied
    if action != "inventory" and name != MARKER and not OBJECT.fullmatch(name or ""):
        return denied
    previous = None
    if action == "write_new":
        if name == MARKER or not body.startswith(AGE) or request.get("sha256") != digest(body):
            return denied
        if name.endswith(".bundle"):
            if name != digest(body) + ".bundle" or "predecessor" in request:
                return denied
        else:
            slot = int(name[:-5])
            if not slot or not re.fullmatch("[0-9a-f]{64}", request.get("predecessor", "")):
                return denied
            previous = MARKER if slot == 1 else f"{slot - 1:016}.json"
    guard = writer_lock(target) if action == "write_new" else nullcontext()
    with guard, server(Path(__file__).parent.parent / target) as sftp:
        names = sftp.names()
        if MARKER not in names:
            return pending
        if action == "inventory":
            objects = sorted(n for n in names if (n == MARKER or OBJECT.fullmatch(n))
                             and published(names, n))
            return dict(completed, objects=objects), b""
        if action == "read":
            return (completed, sftp.read(name)) if published(names, name) else pending
        if previous and (not published(names, previous)
                         or digest(sftp.read(previous)) != request["predecessor"]):
            return {"status": "conflict"}, b""
        if published(names, name):
            return (completed if sftp.read(name) == body else {"status": "conflict"}), b""
        if name in names or name + DONE in names:
            return pending
        # A bundle must leave space for the manifest and both completion files.
        required = 4 if name.endswith(".bundle") else 2
        if len(names) + required > MAX_NAMES:
            return denied
        # Only the exclusive creator can publish. An interrupted reservation stays put.
        sftp.create(name, body)
        if sftp.read(name) != body:
            return pending
        sftp.create(name + DONE, b"")
        return completed, b""


def worker():
    line = sys.stdin.buffer.readline(65537)
    body = sys.stdin.buffer.read(LIMIT + 1)
    if len(line) > 65536 or not line.endswith(b"\n") or len(body) > LIMIT:
        sys.exit(1)
    request = json.loads(line)
    if not isinstance(request, dict):
        sys.exit(1)
    try:
        reply, data = transfer(request, body)
    except OSError:
        reply, data = {"status": "retryable"}, b""
    if (reply["status"] == "completed" and request.get("action") == "write_new"
            and request.get("name") == FIRST and Path(__file__).with_name("drop-reply").exists()):
        return
    header = json.dumps(dict(reply, request=request), separators=(",", ":")).encode()
    sys.stdout.buffer.write(header + b"\n" + data)


class Lab(unittest.TestCase):
    def setUp(self):
        self.assertTrue(SERVER.is_file(), f"Missing OpenSSH server at {SERVER}")
        lab = tempfile.TemporaryDirectory(prefix="mergesync-sftp-")
        self.addCleanup(lab.cleanup)
        self.root = Path(lab.name)
        self.tool = self.root / "tools" / "worker.py"
        self.tool.parent.mkdir()
        shutil.copyfile(__file__, self.tool)
        for area in AREAS:
            (self.root / area).mkdir()


class Storage(Lab):
    def setUp(self):
        super().setUp()
        for area in AREAS:
            (self.root / area / MARKER).write_bytes(AGE + area.encode())

    def call(self, target, action, name=None, body=b"", *, discard=False, **fields):
        request = dict(version=1, job=secrets.token_hex(16), attempt=1, target=target, purpose=target,
                       role="storage", hook="transfer", timeout_ms=30000)
        if action == "describe":
            request["hook"] = "describe"
        else:
            request["action"] = action
        if name is not None:
            request["name"] = name
        if action == "write_new":
            request["sha256"] = digest(body)
        request.update(fields)
        line = json.dumps(request, separators=(",", ":")).encode() + b"\n"
        result = subprocess.run(
            [sys.executable, "-IB", self.tool], input=line + body,
            cwd=self.tool.parent, env={}, timeout=30, check=True,
            stdout=subprocess.DEVNULL if discard else subprocess.PIPE,
        )
        if not discard:
            header, lf, data = result.stdout.partition(b"\n")
            self.assertTrue(lf)
            reply = json.loads(header)
            self.assertEqual(reply.pop("request"), request)
            if action != "read" or reply["status"] != "completed":
                self.assertEqual(data, b"")
            return reply, data

    def test_inventory_and_readback_use_separate_archives(self):
        reply, _ = self.call("shared", "describe")
        self.assertEqual(reply, {"status": "capabilities", "capabilities": [
            "inventory", "read", "write_new", "readback", "conditional_publish"]})
        body = AGE + bytes(range(256)) * 300
        bundle = digest(body) + ".bundle"
        self.assertEqual(self.call("backup", "write_new", bundle, body)[0],
                         {"status": "completed"})
        self.assertEqual(self.call("backup", "read", bundle), ({"status": "completed"}, body))
        for area in AREAS:
            reply, _ = self.call(area, "inventory")
            expected = [MARKER, bundle] if area == "backup" else [MARKER]
            self.assertEqual(reply["status"], "completed")
            self.assertCountEqual(reply["objects"], expected)
            self.assertEqual(self.call(area, "read", MARKER)[1], AGE + area.encode())
        self.assertNotEqual(self.call("shared", "read", bundle)[0]["status"], "completed")

    def test_lost_reply_and_replay_cannot_replace_or_skip_a_revision(self):
        initial = digest(AGE + b"shared")
        body = AGE + b"first"
        write = dict(target="shared", action="write_new", name=FIRST, body=body,
                     job=secrets.token_hex(16), predecessor=initial)
        self.call(**write, discard=True)
        self.assertEqual(self.call("shared", "read", FIRST), ({"status": "completed"}, body))
        self.assertEqual(self.call(**write, attempt=2)[0], {"status": "completed"})
        for name in (FIRST, SECOND):
            reply, _ = self.call("shared", "write_new", name, AGE + b"stale", predecessor=initial)
            self.assertEqual(reply, {"status": "conflict"})
        self.assertEqual(self.call("shared", "read", FIRST)[1], body)
        reply, _ = self.call("shared", "write_new", SECOND, AGE + b"next",
                             predecessor=digest(body))
        self.assertEqual(reply, {"status": "completed"})

    def test_two_writers_never_both_win_the_same_slot(self):
        for area in AREAS:
            def publish(body):
                reply, _ = self.call(area, "write_new", FIRST, body,
                                     predecessor=digest(AGE + area.encode()))
                return reply["status"]

            choices = [AGE + b"A" * 80000, AGE + b"B" * 80000]
            with ThreadPoolExecutor(2) as pool:
                status = list(pool.map(publish, choices))
            self.assertEqual(status.count("completed"), 1, status)
            winner = status.index("completed")
            self.assertIn(status[1 - winner], {"conflict", "retryable"})
            self.assertEqual(publish(choices[1 - winner]), "conflict")
            self.assertEqual(self.call(area, "read", FIRST)[1], choices[winner])

    def fill_to_last_revision(self):
        area = self.root / "backup"
        for i in range(1018):
            (area / f"{i:064x}.bundle").touch()
        (area / (SECOND + DONE)).touch()
        return area

    def test_one_entry_short_refuses_bundle_or_manifest_before_creation(self):
        area = self.fill_to_last_revision()
        unrelated = area / "other"
        unrelated.write_bytes(b"untouched")
        before = set(area.iterdir())
        body = AGE + b"extra"
        reply, _ = self.call("backup", "write_new", digest(body) + ".bundle", body)
        self.assertEqual(reply, {"status": "denied"})
        self.assertEqual(set(area.iterdir()), before)
        (area / "partial").touch()
        (area / "staged").touch()
        before = set(area.iterdir())
        reply, _ = self.call("backup", "write_new", FIRST, body, predecessor=digest(AGE + b"backup"))
        self.assertEqual(reply, {"status": "denied"})
        self.assertEqual(set(area.iterdir()), before)
        self.assertEqual(unrelated.read_bytes(), b"untouched")
        self.assertEqual(self.call("backup", "inventory")[0],
                         {"status": "completed", "objects": [MARKER]})
        self.assertEqual(self.call("backup", "read", MARKER)[1], AGE + b"backup")

    def test_last_revision_allows_one_bundle_then_manifest_and_replay_at_capacity(self):
        area = self.fill_to_last_revision()
        before = set(area.iterdir())
        choices = [AGE + b"A", AGE + b"B"]

        def publish(body):
            return self.call("backup", "write_new", digest(body) + ".bundle", body)[0]["status"]

        with ThreadPoolExecutor(2) as pool:
            status = list(pool.map(publish, choices))
        self.assertEqual(status.count("completed"), 1, status)
        winner = status.index("completed")
        self.assertIn(status[1 - winner], {"denied", "retryable"})
        body = choices[winner]
        name = digest(body) + ".bundle"
        self.assertEqual(publish(choices[1 - winner]), "denied")
        manifest = AGE + b"revision"
        write = dict(target="backup", action="write_new", name=FIRST, body=manifest,
                     predecessor=digest(AGE + b"backup"))
        self.assertEqual(self.call(**write)[0], {"status": "completed"})
        self.assertEqual(publish(body), "completed")
        self.assertEqual(self.call(**write)[0], {"status": "completed"})
        added = {area / n for n in (name, name + DONE, FIRST, FIRST + DONE)}
        self.assertEqual(set(area.iterdir()), before | added)
        self.assertEqual(self.call("backup", "inventory")[0],
                         {"status": "completed", "objects": sorted([MARKER, name, FIRST])})
        self.assertEqual(self.call("backup", "read", name), ({"status": "completed"}, body))
        self.assertEqual(self.call("backup", "read", FIRST), ({"status": "completed"}, manifest))

    def test_interrupted_upload_stays_invisible_and_reserved(self):
        partial = AGE + b"partial"
        reserved = self.root / "backup" / FIRST
        with server(reserved.parent) as sftp, sftp.handle(FIRST, write=True) as handle:
            sftp.command(6, handle + bytes(8) + string(partial))
            sftp.process.kill()
            sftp.process.wait(timeout=5)
        self.assertEqual(self.call("backup", "inventory")[0],
                         {"status": "completed", "objects": [MARKER]})
        self.assertEqual(self.call("backup", "read", FIRST), ({"status": "retryable"}, b""))
        reply, _ = self.call("backup", "write_new", FIRST, AGE + b"replacement",
                             predecessor=digest(AGE + b"backup"))
        self.assertEqual(reply, {"status": "retryable"})
        reply, _ = self.call("backup", "write_new", SECOND, AGE + b"next",
                             predecessor=digest(partial))
        self.assertEqual(reply, {"status": "conflict"})
        self.assertEqual(reserved.read_bytes(), partial)

    def test_untrusted_names_and_bad_digests_are_denied(self):
        body = AGE + b"sample"
        for target, name, fields in [
            ("../backup", FIRST, {"predecessor": digest(AGE + b"backup")}),
            ("backup", "../escape", {}),
            ("backup", MARKER, {}),
            ("backup", FIRST, {}),
            ("backup", "0" * 64 + ".bundle", {}),
            ("backup", digest(body) + ".bundle", {"sha256": "0" * 64}),
            ("backup", digest(body) + ".bundle", {"attempt": 0}),
            ("backup", digest(body) + ".bundle", {"path": "unused"}),
            ("backup", digest(body) + ".bundle", {"job": ""}),
            ("backup", digest(body) + ".bundle", {"purpose": "shared"}),
        ]:
            reply, _ = self.call(target, "write_new", name, body, **fields)
            self.assertEqual(reply, {"status": "denied"})
        self.assertEqual(self.call("shared", "read", "../backup/" + MARKER)[0],
                         {"status": "denied"})
        self.assertEqual(self.call("shared", "inventory", "../backup/")[0],
                         {"status": "denied"})
        self.assertEqual(self.call("backup", "read", MARKER, sha256=digest(body))[0],
                         {"status": "denied"})
        self.assertEqual(list((self.root / "backup").iterdir()), [self.root / "backup" / MARKER])


LAUNCHER = r"""
fn main() -> std::io::Result<()> {
    let script = std::env::current_exe()?.with_extension("py");
    assert_eq!(std::env::args_os().count(), 1);
    assert!(std::env::var_os("MERGESYNC_HOME").is_none());
    assert!(std::fs::read(&script)? == include_bytes!("worker.py"));
    let mut python = std::process::Command::new(env!("LAB_PYTHON"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        python.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let status = python.env_clear().arg("-IB").arg(script).status()?;
    std::process::exit(status.code().unwrap_or(1));
}
"""


class SignedCli(Lab):
    def setUp(self):
        super().setUp()
        default = Path(__file__).resolve().parents[2] / "target"
        target = Path(os.environ.get("CARGO_TARGET_DIR", default))
        name = "mergesync.exe" if os.name == "nt" else "mergesync"
        self.cli = self.root / name
        shutil.copy(target / "debug" / name, self.cli)
        self.provider = self.tool.with_suffix(".exe")
        source = self.tool.with_suffix(".rs")
        source.write_text(LAUNCHER, encoding="utf-8")
        subprocess.run(["rustc", "--edition=2024", source, "-o", self.provider],
                       env=dict(os.environ, LAB_PYTHON=sys.executable),
                       check=True, cwd=self.tool.parent, timeout=60)

    def command(self, project, *args, error=None):
        env = dict(os.environ, MERGESYNC_HOME=str(project.parent / "profiles"))
        result = subprocess.run([self.cli, *args, "--json"], env=env, cwd=project,
                                capture_output=True, timeout=90)
        if error:
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(json.loads(result.stderr)["error"], error)
            return
        self.assertEqual(result.returncode, 0, (args[:2], result.stderr[:400]))
        return json.loads(result.stdout)

    def test_signed_encrypted_backup_and_shared_round_trip(self):
        for area in AREAS:
            with self.subTest(area=area):
                self.exercise(area)

    def provision(self, area):
        writer, reader = (self.root / (area + "-" + user) / "project" for user in ("a", "b"))
        keys = []
        for project in (writer, reader):
            (project / ".git").mkdir(parents=True)
            (project / "notes").mkdir()
            (project / ".syncignore").write_bytes(b"*.tmp\n")
            (project.parent / "mirror").mkdir()
            self.command(project, "init", "--id", "lab-" + area, "--root", "notes")
            keys.append(self.command(project, "encryption", "keygen")["recipient"])
        recipients = self.root / (area + "-recipients")
        recipients.write_bytes("\n".join(keys).encode())
        group = self.command(writer, "encryption", "configure", recipients)["group"]
        self.command(reader, "encryption", "configure", recipients, group)
        mirror = writer.parent / "mirror"
        other = reader.parent / "mirror"
        self.command(writer, "remote", "add", "origin", mirror, "--init")
        receipt = self.command(writer, "signing", "status")
        self.assertEqual(receipt["mode"], "SIGNED_ENCRYPTED")
        self.assertEqual(receipt["revision"], 0)
        for destination in (other, self.root / area):
            shutil.copyfile(mirror / MARKER, destination / MARKER)
        self.command(reader, "signing", "join", receipt["archive"], "0", receipt["head"],
                     receipt["public_key"])
        self.command(reader, "remote", "add", "origin", other)
        if area == "shared":
            peer = self.command(reader, "signing", "status")
            self.command(writer, "signing", "trust", peer["public_key"])
            for project in (writer, reader):
                self.command(project, "connector", "set", area, "direct", self.provider, "30000")
            directions = [(writer, reader), (writer, reader), (reader, writer)]
        else:
            self.command(writer, "connector", "set", area, "direct", self.provider, "30000", "backup")
            self.command(writer, "connector", "run", "pull", error="CONNECTOR_BACKUP_ONLY")
            directions = [(writer, reader), (writer, reader)]
        return directions

    def lose_first_reply(self, writer):
        # The server commits r1 but the CLI never receives the result.
        fault = self.tool.with_name("drop-reply")
        fault.touch(exist_ok=False)
        self.command(writer, "connector", "run", "sync", error="CONNECTOR_INVALID_REPLY")
        fault.unlink()
        self.assertFalse((writer.parent / "mirror" / FIRST).exists())
        with server(self.root / "backup") as sftp:
            self.assertIn(FIRST + DONE, sftp.names())
            return sftp.read(FIRST)

    def recover_backup(self, project, operation):
        # Downstream commands are deliberately unavailable to the backup writer.
        with server(self.root / "backup") as sftp:
            names = sftp.names()
            for name in names:
                if OBJECT.fullmatch(name) and published(names, name):
                    path = project.parent / "mirror" / name
                    if not path.exists():
                        with path.open("xb") as output:
                            output.write(sftp.read(name))
        self.command(project, operation)

    def exercise(self, area):
        directions = self.provision(area)
        mirrors = [project.parent / "mirror" for project in directions[0]]
        data = "notes/record.bin"
        for revision, (source, destination) in enumerate(directions, 1):
            payload = area.encode() + bytes([revision]) + b"\x00\xff\n"
            (source / data).write_bytes(payload)
            lost = area == "backup" and revision == 1
            published_first = self.lose_first_reply(source) if lost else None
            report = self.command(source, "connector", "run", "sync" if revision == 1 else "push")
            self.assertEqual(report["mode"], "SIGNED_ENCRYPTED")
            self.assertEqual(report["remote"], "VERIFIED")
            self.assertEqual(report["pending"], 0)
            if lost:
                self.assertEqual((mirrors[0] / FIRST).read_bytes(), published_first)
            operation = "restore" if revision == 1 else "pull"
            if area == "backup":
                self.recover_backup(destination, operation)
            else:
                self.command(destination, "connector", "run", operation)
            self.assertEqual((destination / data).read_bytes(), payload)
        with server(self.root / area) as reader:
            names = reader.names()
            visible = {n for n in names if not n.endswith(DONE)}
            self.assertEqual(len(visible), 5 if area == "backup" else 7)
            for name in visible:
                self.assertTrue(name == MARKER or OBJECT.fullmatch(name))
                body = reader.read(name)
                self.assertTrue(body.startswith(AGE))
                if name != MARKER:
                    self.assertIn(name + DONE, names)
                for mirror in mirrors:
                    self.assertEqual(digest(body), digest((mirror / name).read_bytes()))


if __name__ == "__main__":
    if sys.argv[1:] in (["--test"], ["--cli"]):
        suite = "Storage" if sys.argv[1] == "--test" else "SignedCli"
        unittest.main(argv=[sys.argv[0], suite], verbosity=2)
    elif len(sys.argv) == 1 and Path(__file__).name == "worker.py":
        worker()
    else:
        sys.exit("Run connector_sftp.py --test or --cli")
