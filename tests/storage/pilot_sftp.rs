//! Windows-only disposable direct SFTP provider. See pilot_sftp.md.
#![cfg_attr(pilot_bootstrap, allow(dead_code))]
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{self, BufRead, Read, Write},
    net::IpAddr,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::Path,
    process::{ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const SSH: &str = r"C:\Windows\System32\OpenSSH\ssh.exe";
const MARKER: &str = "mergesync.json";
const AGE: &[u8] = b"age-encryption.org/v1\n";
const LIMIT: usize = 64 * 1024 * 1024;
const SIDECAR: &str = ".complete";
// Charge a payload and its flag at reservation time. The marker is standalone.
const MAX_CLAIMS: usize = (2048 - 1) / 2;
// Allow recovery beyond the old raw-entry limit. Even 2,048 completed bundle
// names (74 bytes each in JSON) plus the echoed header fit the 256 KiB frame.
const MAX_COMPLETED: usize = 2048;

#[derive(Debug, PartialEq)]
enum Failure {
    Denied,
    Unavailable,
    Conflict,
    Unknown,
}
use Failure::*;
type Result<T> = std::result::Result<T, Failure>;
impl From<io::Error> for Failure {
    fn from(_: io::Error) -> Self {
        Unavailable
    }
}
#[derive(Debug, PartialEq)]
enum Action {
    Describe,
    Inventory,
    Read(String),
    Write {
        name: String,
        data: Vec<u8>,
        predecessor: Option<String>,
    },
}
#[derive(Debug, PartialEq)]
enum Reply {
    Capabilities,
    Objects(Vec<String>),
    Bytes(Vec<u8>),
    Written,
}

struct Binding {
    target: String,
    host: String,
    port: u16,
    user: String,
    directory: String,
}

fn token(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn endpoint(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || (host.len() <= 253
            && host.bytes().any(|c| c.is_ascii_alphabetic())
            && host.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            }))
}

fn private_file(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.file_attributes() & 0x400 != 0 || !(1..=16384).contains(&m.len()) {
        return Err(Denied);
    }
    Ok(())
}

fn read_local(path: &Path) -> Result<String> {
    private_file(path)?;
    let mut text = String::new();
    fs::File::open(path)?
        .take(16385)
        .read_to_string(&mut text)?;
    if text.len() > 16384 || !text.is_ascii() {
        return Err(Denied);
    }
    Ok(text)
}

impl Binding {
    fn parse(values: &str) -> Result<Self> {
        let mut fields = BTreeMap::new();
        for line in values.lines() {
            let (k, v) = line.split_once('=').ok_or(Denied)?;
            if fields.insert(k, v).is_some() {
                return Err(Denied);
            }
        }
        let mut take = |key| fields.remove(key).map(str::to_owned).ok_or(Denied);
        let target = take("target")?;
        let user = take("user")?;
        let host = take("host")?.to_ascii_lowercase();
        let data = take("port")?;
        let port = data.parse::<u16>().map_err(|_| Denied)?;
        let directory = take("directory")?;
        if !fields.is_empty()
            || !matches!(target.as_str(), "backup" | "shared")
            || !token(&user)
            || !endpoint(&host)
            || port == 0
            || port.to_string() != data
            || directory.len() > 512
            || !directory.starts_with('/')
            || (directory != "/" && !directory[1..].split('/').all(token))
        {
            return Err(Denied);
        }
        Ok(Self {
            target,
            user,
            host,
            port,
            directory,
        })
    }

    fn pin(&self, path: &Path) -> Result<()> {
        let text = read_local(path)?;
        let name = if self.port == 22 {
            self.host.clone()
        } else {
            format!("[{}]:{}", self.host, self.port)
        };
        let fields: Vec<_> = text.split_ascii_whitespace().collect();
        if text.lines().count() != 1
            || fields.len() != 3
            || fields[0] != name
            || fields[1] != "ssh-ed25519"
            || fields[2].len() != 68
            || !fields[2].starts_with("AAAAC3NzaC1lZDI1NTE5AAAAI")
            || !fields[2]
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c))
        {
            return Err(Denied);
        }
        Ok(())
    }

    fn ssh(&self, root: &Path) -> Result<Command> {
        // Avoid OpenSSH token/environment expansion in options containing file names.
        let local = root.to_str().ok_or(Denied)?.replace('\\', "/");
        if !root.is_absolute()
            || local.as_bytes().get(1..3) != Some(b":/")
            || local.chars().any(|c| c.is_control() || "%$\"".contains(c))
        {
            return Err(Denied);
        }
        for dir in root.ancestors() {
            let meta = fs::symlink_metadata(dir)?;
            if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
                return Err(Denied);
            }
        }
        self.pin(&root.join("known_hosts"))?;
        private_file(&root.join("id_ed25519"))?;
        let mut cmd = Command::new(SSH);
        cmd.current_dir(root)
            .env_clear()
            .env("PROGRAMDATA", root)
            .env("SYSTEMROOT", r"C:\Windows")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .args(["-F", "none", "-T", "-a", "-x", "-S", "none", "-i"])
            .arg(format!("{local}/id_ed25519"))
            .args([
                "-oBatchMode=yes",
                "-oIdentitiesOnly=yes",
                "-oIdentityAgent=none",
                "-oCertificateFile=none",
                "-oPreferredAuthentications=publickey",
                "-oPasswordAuthentication=no",
                "-oKbdInteractiveAuthentication=no",
                "-oPubkeyAcceptedAlgorithms=ssh-ed25519",
                "-oStrictHostKeyChecking=yes",
                "-oHostKeyAlgorithms=ssh-ed25519",
                "-oVerifyHostKeyDNS=no",
                "-oUpdateHostKeys=no",
                "-oClearAllForwardings=yes",
                "-oConnectionAttempts=1",
                "-oConnectTimeout=8",
                "-oServerAliveInterval=5",
                "-oServerAliveCountMax=1",
            ])
            .arg(format!("-oUserKnownHostsFile=\"{local}/known_hosts\""))
            .arg(format!("-oGlobalKnownHostsFile=\"{local}/known_hosts\""))
            .arg("-p")
            .arg(self.port.to_string())
            .arg("-l")
            .arg(&self.user)
            .arg("-s")
            .arg(&self.host)
            .arg("sftp");
        Ok(cmd)
    }
}

fn digest(data: &[u8]) -> Result<String> {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptHash(
            provider: usize,
            secret: *const u8,
            secret_len: u32,
            input: *const u8,
            len: u32,
            out: *mut u8,
            out_len: u32,
        ) -> i32;
    }
    const BCRYPT_SHA256_ALG_HANDLE: usize = 0x41;
    let mut out = [0u8; 32];
    let len = data.len().try_into().map_err(|_| Denied)?;
    // SAFETY: Windows 10+ CNG SHA-256 pseudo-handle, no HMAC key. Both slices
    // stay live for the synchronous call and their exact byte lengths are passed.
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            std::ptr::null(),
            0,
            data.as_ptr(),
            len,
            out.as_mut_ptr(),
            32,
        )
    };
    if status != 0 {
        return Err(Unavailable);
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}
fn slot(name: &str) -> Option<u64> {
    let s = name.strip_suffix(".json")?;
    if s.len() != 16 || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|n| *n > 0)
}
fn object(name: &str) -> bool {
    slot(name).is_some() || name.strip_suffix(".bundle").is_some_and(hash)
}

// Only the flat, compact JSON emitted by the direct v1 connector. Values are
// ASCII tokens or canonical unsigned integers. Reject escapes and duplicates.
fn parse(line: &str, body: Vec<u8>, target: &str) -> Result<(Action, Duration)> {
    fn quoted(raw: &str) -> Result<&str> {
        raw.strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .filter(|v| token(v))
            .ok_or(Denied)
    }
    let raw = line
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or(Denied)?;
    let mut f = BTreeMap::new();
    for pair in raw.split(',') {
        let (key, value) = pair.split_once(':').ok_or(Denied)?;
        let key = quoted(key)?;
        let v = if matches!(key, "version" | "attempt" | "timeout_ms") {
            if value
                .parse::<u64>()
                .ok()
                .filter(|n| *n > 0 && n.to_string() == value)
                .is_none()
            {
                return Err(Denied);
            }
            value
        } else {
            quoted(value)?
        };
        if f.insert(key, v).is_some() {
            return Err(Denied);
        }
    }
    if f.remove("version") != Some("1")
        || f.remove("role") != Some("storage")
        || f.remove("target") != Some(target)
        || f.remove("purpose") != Some(target)
        || f.remove("job").is_none()
        || f.remove("attempt").is_none()
        || body.len() > LIMIT
    {
        return Err(Denied);
    }
    let ms = f
        .remove("timeout_ms")
        .ok_or(Denied)?
        .parse::<u64>()
        .map_err(|_| Denied)?;
    if ms > 120000 {
        return Err(Denied);
    }
    let action = match (f.remove("hook"), f.remove("action"), f.remove("name")) {
        (Some("describe"), None, None) if body.is_empty() => Action::Describe,
        (Some("transfer"), Some("inventory"), None) if body.is_empty() => Action::Inventory,
        (Some("transfer"), Some("read"), Some(name))
            if body.is_empty() && (name == MARKER || object(name)) =>
        {
            Action::Read(name.into())
        }
        (Some("transfer"), Some("write_new"), Some(name))
            if object(name) && body.starts_with(AGE) =>
        {
            let sha = f.remove("sha256").ok_or(Denied)?;
            if digest(&body)? != sha {
                return Err(Denied);
            }
            let predecessor = if slot(name).is_some() {
                Some(
                    f.remove("predecessor")
                        .filter(|p| hash(p))
                        .ok_or(Denied)?
                        .into(),
                )
            } else {
                if name.strip_suffix(".bundle") != Some(sha) {
                    return Err(Denied);
                }
                None
            };
            Action::Write {
                name: name.into(),
                data: body,
                predecessor,
            }
        }
        _ => return Err(Denied),
    };
    if !f.is_empty() {
        return Err(Denied);
    }
    Ok((action, Duration::from_millis(ms)))
}

fn string(bytes: &[u8]) -> Vec<u8> {
    [&(bytes.len() as u32).to_be_bytes()[..], bytes].concat()
}

struct Packet<'a>(&'a [u8]);
impl<'a> Packet<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n).ok_or(Unavailable)?;
        self.0 = rest;
        Ok(head)
    }
    fn number(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn blob(&mut self) -> Result<&'a [u8]> {
        let n = self.number()?;
        self.take(n as usize)
    }
    fn entry(&mut self) -> Result<(&'a str, u32, u64)> {
        let name = std::str::from_utf8(self.blob()?).map_err(|_| Unavailable)?;
        self.blob()?; // longname
        let (mode, size) = self.attributes()?;
        Ok((name, mode, size))
    }
    fn attributes(&mut self) -> Result<(u32, u64)> {
        let flags = self.number()?;
        if flags & 5 != 5 || flags & !0x8000000f != 0 {
            return Err(Unavailable);
        }
        let size = u64::from_be_bytes(self.take(8)?.try_into().unwrap());
        if flags & 2 != 0 {
            self.take(8)?;
        } // uid/gid
        let mode = self.number()?;
        if flags & 8 != 0 {
            self.take(8)?;
        } // atime/mtime
        if flags & 0x80000000 != 0 {
            for _ in 0..self.number()? {
                self.blob()?;
                self.blob()?;
            }
        }
        Ok((mode, size))
    }
}

struct Sftp {
    tx: ChildStdin,
    rx: ChildStdout,
    sequence: u32,
    directory: String,
}
impl Sftp {
    fn path(&self, name: &str) -> Vec<u8> {
        string(format!("{}/{}", self.directory.trim_end_matches('/'), name).as_bytes())
    }
    fn packet(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        self.tx.write_all(&string(data))?;
        self.tx.flush()?;
        let mut length = [0; 4];
        self.rx.read_exact(&mut length)?;
        let size = u32::from_be_bytes(length) as usize;
        if !(5..=256 * 1024).contains(&size) {
            return Err(Unavailable);
        }
        let mut packet = vec![0; size];
        self.rx.read_exact(&mut packet)?;
        Ok(packet)
    }
    // One v3 request in flight. None is a successful STATUS or end of stream.
    fn call(&mut self, op: u8, data: &[u8], expected: u8) -> Result<Option<Vec<u8>>> {
        self.sequence += 1;
        let req = [&[op][..], &self.sequence.to_be_bytes(), data].concat();
        let frame = self.packet(&req)?;
        let mut p = Packet(&frame[1..]);
        if p.number()? != self.sequence {
            return Err(Unavailable);
        }
        if frame[0] == 101 {
            return match p.number()? {
                0 if expected == 101 => Ok(None),
                1 if matches!(op, 5 | 12) => Ok(None),
                _ => Err(Unavailable),
            };
        }
        if frame[0] != expected {
            return Err(Unavailable);
        }
        Ok(Some(p.0.to_vec()))
    }
    fn handle(&mut self, op: u8, request: &[u8]) -> Result<Vec<u8>> {
        let reply = self.call(op, request, 102)?.ok_or(Unavailable)?;
        let mut p = Packet(&reply);
        let handle = p.blob()?;
        if !p.0.is_empty() || handle.len() > 256 {
            return Err(Unavailable);
        }
        Ok(string(handle))
    }
    fn scan(&mut self, mut visit: impl FnMut(&str) -> Result<()>) -> Result<()> {
        let handle = self.handle(11, &string(self.directory.as_bytes()))?;
        while let Some(page) = self.call(12, &handle, 104)? {
            let mut p = Packet(&page);
            let count = p.number()?;
            // Each entry includes two length fields, flags, size and mode.
            if count == 0 || count as usize > p.0.len() / 24 {
                return Err(Unavailable);
            }
            for _ in 0..count {
                let (name, mode, len) = p.entry()?;
                if matches!(name, "." | "..") {
                    continue;
                }
                let sidecar = name.strip_suffix(SIDECAR);
                if mode & 0o170000 != 0o100000
                    || len > LIMIT as u64
                    || (sidecar.is_some() && len != 0)
                    || (name != MARKER && !object(sidecar.unwrap_or(name)))
                {
                    return Err(Denied);
                }
                visit(name)?;
            }
            if !p.0.is_empty() {
                return Err(Unavailable);
            }
        }
        self.call(4, &handle, 101)?;
        Ok(())
    }

    fn inventory(&mut self) -> Result<(BTreeSet<String>, usize)> {
        let mut names = BTreeSet::new();
        let mut claims = 0usize;
        let mut completed = 0;
        self.scan(|name| {
            if name.ends_with(SIDECAR) {
                completed += 1;
                if completed > MAX_COMPLETED {
                    return Err(Denied);
                }
            } else if name != MARKER {
                claims = claims.saturating_add(1);
                if claims > MAX_CLAIMS {
                    return Ok(());
                }
            }
            if !names.insert(name.to_owned()) {
                return Err(Denied);
            }
            Ok(())
        })?;
        if !names.contains(MARKER) {
            return Err(Denied);
        }
        // After racing reservations or a legacy overrun, keep only bounded
        // state. Check payload existence for every discovered completion flag.
        if claims > MAX_CLAIMS {
            self.scan(|name| {
                if names.contains(&format!("{name}{SIDECAR}")) {
                    names.insert(name.to_owned());
                }
                Ok(())
            })?;
        }
        if names
            .iter()
            .filter_map(|n| n.strip_suffix(SIDECAR))
            .any(|n| !names.contains(n))
        {
            return Err(Unknown);
        }
        Ok((names, claims))
    }
    fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        let handle = self.handle(
            3,
            &[
                self.path(name),
                1u32.to_be_bytes().into(),
                0u32.to_be_bytes().into(),
            ]
            .concat(),
        )?;
        let mut data = Vec::new();
        loop {
            let request = [
                &handle[..],
                &(data.len() as u64).to_be_bytes(),
                &32768u32.to_be_bytes(),
            ]
            .concat();
            let Some(frame) = self.call(5, &request, 103)? else {
                break;
            };
            let mut p = Packet(&frame);
            let part = p.blob()?;
            if !p.0.is_empty()
                || part.is_empty()
                || part.len() > 32768
                || data.len() + part.len() > LIMIT
            {
                return Err(Unavailable);
            }
            data.extend_from_slice(part);
        }
        self.call(4, &handle, 101)?;
        if !data.starts_with(AGE) {
            return Err(Denied);
        }
        Ok(data)
    }
    fn create(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.create_exclusive(name, bytes, 0o640)
    }
    fn create_exclusive(&mut self, name: &str, bytes: &[u8], mode: u32) -> Result<()> {
        let mut request = self.path(name);
        // SSH_FXF_WRITE | CREAT | EXCL, permissions only.
        for field in [2u32 | 8 | 32, 4, mode] {
            request.extend(field.to_be_bytes());
        }
        let handle = self.handle(3, &request)?;
        let mut offset = 0u64;
        for chunk in bytes.chunks(32768) {
            let request = [&handle[..], &offset.to_be_bytes(), &string(chunk)].concat();
            self.call(6, &request, 101)?;
            offset += chunk.len() as u64;
        }
        self.call(4, &handle, 101)?;
        Ok(())
    }
    fn initialize(&mut self) -> Result<()> {
        if !self.packet(&[1, 0, 0, 0, 3])?.starts_with(&[2, 0, 0, 0, 3]) {
            return Err(Unavailable);
        }
        Ok(())
    }
    fn transfer(&mut self, action: Action) -> Result<Reply> {
        self.initialize()?;
        let (names, claims) = self.inventory()?;
        let published = |name: &str| {
            names.contains(name) && (name == MARKER || names.contains(&format!("{name}{SIDECAR}")))
        };
        let latest = names
            .iter()
            .filter(|n| published(n))
            .filter_map(|n| slot(n))
            .count() as u64;
        if (1..=latest).any(|n| !published(&format!("{n:016}.json"))) {
            return Err(Conflict);
        }
        match action {
            Action::Describe => Err(Denied),
            Action::Inventory => Ok(Reply::Objects(
                names.iter().filter(|n| published(n)).cloned().collect(),
            )),
            Action::Read(name) => {
                if !published(&name) {
                    return Err(Unknown);
                }
                Ok(Reply::Bytes(self.read(&name)?))
            }
            Action::Write {
                name,
                data,
                predecessor,
            } => {
                if let Some(n) = slot(&name) {
                    let previous = if n == 1 {
                        MARKER.to_owned()
                    } else {
                        format!("{:016}.json", n - 1)
                    };
                    if n > latest + 1
                        || !published(&previous)
                        || Some(digest(&self.read(&previous)?)?) != predecessor
                    {
                        return Err(Conflict);
                    }
                }
                if published(&name) {
                    return if self.read(&name)? == data {
                        Ok(Reply::Written)
                    } else {
                        Err(Conflict)
                    };
                }
                let flag = format!("{name}{SIDECAR}");
                if names.contains(&name) || names.contains(&flag) {
                    return Err(Unknown);
                }
                // A new bundle also needs space for its following manifest.
                let reserve = usize::from(name.ends_with(".bundle"));
                if claims.saturating_add(1 + reserve) > MAX_CLAIMS {
                    return Err(Denied);
                }
                // Never promote somebody else's reservation. A failed operation
                // can leave an invisible claim requiring operator reconciliation.
                self.create(&name, &data)?;
                if self.read(&name)? != data {
                    return Err(Unknown);
                }
                // Concurrent writers may have passed the same preflight. Count
                // their reservations too before exposing our completed bytes.
                let mut after = 0usize;
                self.scan(|n| {
                    if object(n) {
                        after += 1;
                        if after + reserve > MAX_CLAIMS {
                            return Err(Unknown);
                        }
                    }
                    Ok(())
                })?;
                self.create(&flag, &[])?;
                Ok(Reply::Written)
            }
        }
    }
}

fn exchange(cmd: Command, directory: String, action: Action, timeout: Duration) -> Result<Reply> {
    if matches!(&action,Action::Write{data,..} if data.len()>LIMIT) {
        return Err(Denied);
    }
    let writing = matches!(action, Action::Write { .. });
    let result = supervise(cmd, timeout, move |tx, rx| {
        Sftp {
            tx,
            rx,
            sequence: 0,
            directory,
        }
        .transfer(action)
    });
    match result {
        Err(Unavailable) if writing => Err(Unknown),
        other => other,
    }
}

fn supervise(
    mut cmd: Command,
    timeout: Duration,
    work: impl FnOnce(ChildStdin, ChildStdout) -> Result<Reply> + Send + 'static,
) -> Result<Reply> {
    let end = Instant::now() + timeout;
    let mut child = cmd
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| {
        let tx = child.stdin.take().ok_or(Unavailable)?;
        let rx = child.stdout.take().ok_or(Unavailable)?;
        let (send, recv) = mpsc::channel();
        thread::Builder::new().spawn(move || {
            let _ = send.send(work(tx, rx));
        })?;
        let reply = recv
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .map_err(|_| Unavailable)??;
        while Instant::now() < end {
            if let Some(status) = child.try_wait()? {
                return if status.success() {
                    Ok(reply)
                } else {
                    Err(Unavailable)
                };
            }
            thread::sleep(Duration::from_millis(2));
        }
        Err(Unavailable)
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn respond(mut out: impl Write, line: &str, reply: Result<Reply>) -> Result<()> {
    write!(out, "{{\"request\":{line},\"status\":")?;
    match reply {
        Err(e) => {
            let status = match e {
                Denied => "denied",
                Conflict => "conflict",
                Unknown => "unknown",
                Unavailable => "unavailable",
            };
            writeln!(out, "\"{status}\"}}")?;
        }
        Ok(Reply::Capabilities) => out.write_all(
            b"\"capabilities\",\"capabilities\":[\"inventory\",\"read\",\
              \"write_new\",\"readback\",\"conditional_publish\"]}\n",
        )?,
        Ok(Reply::Written) => out.write_all(b"\"completed\"}\n")?,
        Ok(Reply::Bytes(data)) => {
            out.write_all(b"\"completed\"}\n")?;
            out.write_all(&data)?;
        }
        Ok(Reply::Objects(names)) => {
            // All names are flat ASCII tokens from the checked inventory.
            let objects = names
                .iter()
                .map(|n| format!("\"{n}\""))
                .collect::<Vec<_>>()
                .join(",");
            writeln!(out, "\"completed\",\"objects\":[{objects}]}}")?;
        }
    }
    out.flush()?;
    Ok(())
}

fn run() -> Result<()> {
    let started = Instant::now();
    if env::args_os().count() != 1 {
        return Err(Denied);
    }
    let exe = env::current_exe()?;
    let root = exe.parent().ok_or(Denied)?;
    let mut input = io::stdin().lock();
    let mut line = String::new();
    input.by_ref().take(4097).read_line(&mut line)?;
    if line.len() > 4096 || line.pop() != Some('\n') {
        return Err(Denied);
    }
    let mut data = Vec::new();
    input.by_ref().take(LIMIT as u64).read_to_end(&mut data)?;
    if input.read(&mut [0])? != 0 {
        return Err(Denied);
    }
    let binding = Binding::parse(&read_local(&root.join("pilot.conf"))?)?;
    let (action, timeout) = parse(&line, data, &binding.target)?;
    let outcome = (|| {
        let cmd = binding.ssh(root)?;
        if action == Action::Describe {
            return Ok(Reply::Capabilities);
        }
        let margin = (timeout / 5).min(Duration::from_secs(1));
        let budget = timeout
            .checked_sub(started.elapsed() + margin)
            .ok_or(Unavailable)?;
        exchange(cmd, binding.directory, action, budget)
    })();
    respond(io::stdout().lock(), &line, outcome)
}

#[cfg(not(pilot_bootstrap))]
fn main() {
    if run().is_err() {
        std::process::exit(1);
    }
}

#[cfg(pilot_bootstrap)]
#[path = "pilot_sftp_bootstrap.rs"]
mod bootstrap;

#[cfg(pilot_bootstrap)]
fn main() {
    bootstrap::main()
}

#[cfg(test)]
#[path = "pilot_sftp_tests.rs"]
mod tests;
