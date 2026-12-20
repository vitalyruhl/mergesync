//! Optional, self-reported snapshot labels. No display field grants authority.
use super::*;
use serde_json::{Value, json};
use std::process::{Command, Stdio};

const INVALID: Error = Error::Sync("INVALID_IDENTITY");
const DEFAULT_EMAIL: &str = "mergesync@localhost";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub name: String,
    pub email: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

fn label(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.trim() == value
        && !value.chars().any(|c| {
            c.is_control() || matches!(c,'<'|'>'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}

fn github_user() -> Result<String> {
    // Query only on an explicit shortcut. Never read or persist a token.
    let output = Command::new("gh")
        .args(["api", "--hostname", "github.com", "user", "--jq", ".login"])
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| Error::Sync("GITHUB_IDENTITY_UNAVAILABLE"))?;
    let login = String::from_utf8_lossy(&output.stdout);
    let login = login.trim();
    if !output.status.success()
        || login.is_empty()
        || login.len() > 64
        || !login
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return fail("GITHUB_IDENTITY_UNAVAILABLE");
    }
    Ok(login.into())
}

fn local(key: &str) -> Result<String> {
    let value = env::var(key).map_err(|_| Error::Sync("LOCAL_IDENTITY_UNAVAILABLE"))?;
    if !label(&value) {
        return fail("LOCAL_IDENTITY_UNAVAILABLE");
    }
    Ok(value)
}

fn machine() -> Result<String> {
    if cfg!(windows) {
        return local("COMPUTERNAME");
    }
    if let Ok(name) = local("HOSTNAME") {
        return Ok(name);
    }
    let result = Command::new("hostname")
        .stdin(Stdio::null())
        .output()
        .map_err(|_| Error::Sync("LOCAL_IDENTITY_UNAVAILABLE"))?;
    let host = String::from_utf8_lossy(&result.stdout);
    if !result.status.success() || !label(host.trim()) {
        return fail("LOCAL_IDENTITY_UNAVAILABLE");
    }
    Ok(host.trim().into())
}

impl Identity {
    pub fn resolve(
        user: &str,
        email: Option<&str>,
        device: Option<&str>,
        agent: Option<&str>,
    ) -> Result<Self> {
        let local_user = user.eq_ignore_ascii_case("@localuser");
        let name = match user.to_ascii_lowercase().as_str() {
            "@git" | "@github" | "@gh" => github_user()?,
            "@localuser" => local(if cfg!(windows) { "USERNAME" } else { "USER" })?,
            _ if user.starts_with('@') => return Err(INVALID),
            _ => user.to_string(),
        };
        let device = match device {
            Some(s) if s.eq_ignore_ascii_case("@machine") => Some(machine()?),
            Some(s) => Some(s.to_string()),
            None if local_user => Some(machine()?),
            None => None,
        };
        let value = Self {
            name,
            email: email.unwrap_or(DEFAULT_EMAIL).into(),
            device,
            agent: agent.map(str::to_string),
        };
        value.validate()?;
        Ok(value)
    }

    pub(in crate::sync) fn validate(&self) -> Result<()> {
        let mail = &self.email;
        let (left, right) = mail.split_once('@').ok_or(INVALID)?;
        if !label(&self.name)
            || self.name.starts_with(['.', ',', ';', ':'])
            || self.name.ends_with(['.', ',', ';', ':'])
            || !label(mail)
            || left.is_empty()
            || right.is_empty()
            || right.contains('@')
            || mail.chars().any(char::is_whitespace)
            || self.device.as_deref().is_some_and(|s| !label(s))
            || self.agent.as_deref().is_some_and(|s| !label(s))
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    schema: u32,
    author: Option<Identity>,
}

impl Profile {
    // A sidecar keeps both the archive and older config.json readers compatible.
    pub(super) fn read_author(&self) -> Result<Option<Identity>> {
        if self.require_uac {
            return Ok(None);
        }
        let path = self.file.with_file_name("identity.json");
        if !marker(
            self.file.parent().ok_or(Error::UnsafePath)?,
            "identity.json",
        )? {
            return Ok(None);
        }
        let settings: Settings = serde_json::from_slice(&read(&path)?).map_err(|_| INVALID)?;
        if settings.schema != 1 {
            return Err(INVALID);
        }
        if let Some(author) = &settings.author {
            author.validate()?;
        }
        Ok(settings.author)
    }

    pub fn identity(&self) -> Value {
        json!({"author":self.author,"public_key":self.signing.as_ref().map(|p|&p.public_key),
            "project":self.id,"authority":if self.signing.is_some() {"signing_key_only"} else {"unsigned"}})
    }

    pub fn set_identity(&mut self, author: Option<Identity>) -> Result<()> {
        if self.require_uac {
            return fail("PROTECTED_IDENTITY_UNSUPPORTED");
        }
        if let Some(value) = &author {
            value.validate()?;
        }
        let _lock = self.lock_settings()?;
        if self.author == author {
            return Ok(());
        }
        let path = self.file.with_file_name("identity.json");
        let data = serde_json::to_vec_pretty(&Settings {
            schema: 1,
            author: author.clone(),
        })
        .map_err(|_| INVALID)?;
        save(&path, &data, true)?;
        let before = self.author.take();
        self.author = author;
        self.record_change(
            if self.author.is_some() {
                "identity.set"
            } else {
                "identity.clear"
            },
            json!(before),
            json!(self.author),
        )
    }
}
