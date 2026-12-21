//! One child, one bounded request, one bound reply, no shell or listeners.
use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const HEADER_LIMIT: usize = 256 * 1024;
const OBJECT_LIMIT: usize = 64 * 1024 * 1024;
const TIMEOUT: Error = Error::Sync("CONNECTOR_TIMEOUT");
const UNAVAILABLE: Error = Error::Sync("CONNECTOR_UNAVAILABLE");
const INVALID: Error = Error::Sync("CONNECTOR_INVALID_REPLY");

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    job: String,
    attempt: u64,
    target: String,
    purpose: String,
    role: String,
    hook: String,
    timeout_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    handle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    predecessor: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    request: Request,
    status: String,
    handle: Option<String>,
    capabilities: Option<Vec<String>>,
    objects: Option<Vec<String>>,
}

pub(in crate::sync::config) fn check_size(payload: &[u8]) -> Result<()> {
    if payload.len() > OBJECT_LIMIT {
        return fail("CONNECTOR_OBJECT_TOO_LARGE");
    }
    Ok(())
}

// Keep both pipe directions independent. A worker can stop reading mid-object
// or exit while another process still holds a pipe. Neither can delay the caller
// indefinitely or re-enter MergeSync after the request returns.
fn exchange(provider: &Provider, request: &Request, payload: &[u8]) -> Result<(Reply, Vec<u8>)> {
    check_size(payload)?;
    let mut header = serde_json::to_vec(request).map_err(|_| BAD)?;
    header.push(b'\n');
    let body = payload.to_owned();
    let limit = if request.action.as_deref() == Some("read") {
        OBJECT_LIMIT
    } else {
        0
    };
    let mut command = Command::new(&provider.path);
    command
        .current_dir(provider.path.parent().ok_or(TOOL)?)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let deadline = Instant::now() + Duration::from_millis(request.timeout_ms);
    let mut child = command.spawn().map_err(|_| UNAVAILABLE)?;
    let result = (|| {
        let mut stdin = child.stdin.take().ok_or(UNAVAILABLE)?;
        let stdout = child.stdout.take().ok_or(UNAVAILABLE)?;
        let (sent, writer) = mpsc::channel();
        let (received, reader) = mpsc::channel();
        thread::Builder::new()
            .spawn(move || {
                let _ = sent.send(
                    stdin
                        .write_all(&header)
                        .and_then(|_| stdin.write_all(&body)),
                );
            })
            .map_err(|_| UNAVAILABLE)?;
        thread::Builder::new()
            .spawn(move || {
                let _ = received.send(read_frame(stdout, limit));
            })
            .map_err(|_| UNAVAILABLE)?;
        let remaining = || deadline.saturating_duration_since(Instant::now());
        writer
            .recv_timeout(remaining())
            .map_err(|_| TIMEOUT)?
            .map_err(|_| UNAVAILABLE)?;
        let (reply, data) = reader.recv_timeout(remaining()).map_err(|_| TIMEOUT)??;
        loop {
            if remaining().is_zero() {
                return Err(TIMEOUT);
            }
            if let Some(status) = child.try_wait().map_err(|_| UNAVAILABLE)? {
                if !status.success() {
                    return Err(UNAVAILABLE);
                }
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        if reply.request != *request {
            return Err(INVALID);
        }
        match reply.status.as_str() {
            "denied" => fail("CONNECTOR_DENIED"),
            "cancelled" => fail("CONNECTOR_CANCELLED"),
            "conflict" => fail("CONNECTOR_CONFLICT"),
            "unknown" => fail("CONNECTOR_OUTCOME_UNKNOWN"),
            "retryable" | "unavailable" => Err(UNAVAILABLE),
            "cleanup_pending" => Err(CLEANUP),
            _ => Ok((reply, data)),
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn read_frame(output: impl Read, limit: usize) -> Result<(Reply, Vec<u8>)> {
    let mut input = BufReader::new(output);
    let mut header = Vec::new();
    input
        .by_ref()
        .take(HEADER_LIMIT as u64 + 1)
        .read_until(b'\n', &mut header)
        .map_err(|_| INVALID)?;
    if header.len() > HEADER_LIMIT || header.last() != Some(&b'\n') {
        return Err(INVALID);
    }
    let reply: Reply = serde_json::from_slice(&header).map_err(|_| INVALID)?;
    let mut data = vec![];
    input
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| INVALID)?;
    if data.len() > limit {
        return Err(INVALID);
    }
    Ok((reply, data))
}

impl Session {
    fn call(
        &self,
        role: &str,
        hook: &str,
        action: Option<&str>,
        name: Option<&str>,
        predecessor: Option<&str>,
        payload: &[u8],
    ) -> Result<(Reply, Vec<u8>)> {
        let config = &self.config;
        let provider = match role {
            "connection" => &config.connection,
            "storage" => &config.transfer,
            _ => return Err(BAD),
        }
        .as_ref()
        .ok_or(BAD)?;
        let mut random = [0; 8];
        getrandom::fill(&mut random).map_err(|_| BAD)?;
        let request = Request {
            version: 1,
            job: self.usage.job.clone(),
            // A retry after a crash gets a distinct challenge, including release.
            attempt: u64::from_le_bytes(random) % ((1 << 53) - 1) + 1,
            target: config.target.clone(),
            purpose: config.purpose().into(),
            role: role.to_owned(),
            hook: hook.to_owned(),
            timeout_ms: config.timeout_ms,
            handle: self.usage.handle.clone(),
            action: action.map(str::to_owned),
            name: name.map(str::to_owned),
            sha256: (!payload.is_empty()).then(|| digest(payload)),
            predecessor: predecessor.map(str::to_owned),
        };
        if &Provider::pin(&self.profile, &provider.path)? != provider {
            return Err(TOOL);
        }
        let result = exchange(provider, &request, payload)?;
        let reply = &result.0;
        if reply.handle.is_some() != (hook == "acquire")
            || reply.capabilities.is_some() != (hook == "describe")
            || reply.objects.is_some() != (action == Some("inventory"))
        {
            return Err(INVALID);
        }
        Ok(result)
    }

    fn describe(&self, role: &str, required: &[&str]) -> Result<()> {
        let reply = self.call(role, "describe", None, None, None, &[])?.0;
        let caps = reply.capabilities.ok_or(INVALID)?;
        if reply.status != "capabilities"
            || !required.iter().all(|cap| caps.iter().any(|c| c == cap))
        {
            return fail("CONNECTOR_UNSUPPORTED");
        }
        Ok(())
    }

    pub(super) fn negotiate(&self) -> Result<()> {
        if self.config.connection.is_some() {
            self.describe("connection", &["acquire", "release"])?;
        }
        if self.config.transfer.is_some() {
            let mut required = vec!["inventory", "read", "readback"];
            if self.writing {
                required.extend(["write_new", "conditional_publish"]);
            }
            self.describe("storage", &required)?;
        }
        Ok(())
    }

    pub(super) fn acquire(&self) -> Result<String> {
        let reply = self.call("connection", "acquire", None, None, None, &[])?.0;
        if reply.status != "ready" {
            return Err(INVALID);
        }
        reply.handle.filter(|s| token(s)).ok_or(INVALID)
    }

    pub(super) fn release(&self) -> Result<()> {
        let reply = self.call("connection", "release", None, None, None, &[])?.0;
        if reply.status != "released" {
            return Err(CLEANUP);
        }
        Ok(())
    }

    pub(super) fn list(&self) -> Result<Vec<String>> {
        let reply = self
            .call("storage", "transfer", Some("inventory"), None, None, &[])?
            .0;
        if reply.status != "completed" {
            return Err(INVALID);
        }
        reply.objects.ok_or(INVALID)
    }

    pub(super) fn retrieve(&self, name: &str) -> Result<Vec<u8>> {
        let (reply, bytes) =
            self.call("storage", "transfer", Some("read"), Some(name), None, &[])?;
        if reply.status != "completed" || !bytes.starts_with(b"age-encryption.org/v1\n") {
            return Err(INVALID);
        }
        Ok(bytes)
    }

    pub(super) fn put(&self, name: &str, bytes: &[u8], predecessor: Option<&str>) -> Result<()> {
        if !self.writing || !bytes.starts_with(b"age-encryption.org/v1\n") {
            return Err(BAD);
        }
        let reply = self
            .call(
                "storage",
                "transfer",
                Some("write_new"),
                Some(name),
                predecessor,
                bytes,
            )?
            .0;
        if reply.status != "completed" {
            return Err(INVALID);
        }
        if self.retrieve(name)? != bytes {
            return fail("CONNECTOR_READBACK_FAILED");
        }
        Ok(())
    }
}
