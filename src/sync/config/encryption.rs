//! Opt-in encryption for fresh ordinary profiles. Only public recipients and
//! the independently shared group identifier are part of the configuration.
use super::*;
use crate::{exchange, sync::encode};
use age::{pq, secrecy::ExposeSecret};
use serde_json::{Value, json};
use std::io::{Read, Write};
use zeroize::Zeroizing;

const BAD: Error = Error::Sync("INVALID_ENCRYPTION_POLICY");
const KEY: Error = Error::Sync("ENCRYPTION_KEY_UNAVAILABLE");
const KEY_FILE: &str = "identity.agekey";
const MAX_RECIPIENTS: usize = 32;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Encryption {
    group: String,
    recipients: Vec<String>,
    #[serde(skip)]
    dir: PathBuf,
}

fn identity(dir: &Path) -> Result<pq::Identity> {
    let file = exchange::private_file(dir, KEY_FILE).map_err(|_| KEY)?;
    let mut secret = Zeroizing::new(String::new());
    file.take(8193)
        .read_to_string(&mut secret)
        .map_err(|_| KEY)?;
    if secret.len() > 8192 {
        return Err(KEY);
    }
    secret.parse().map_err(|_| KEY)
}

impl Encryption {
    pub(super) fn recipient_ids(&self) -> std::collections::BTreeSet<String> {
        self.recipients
            .iter()
            .map(|r| digest(r.as_bytes()))
            .collect()
    }

    pub(super) fn bind(&mut self, dir: PathBuf) -> Result<()> {
        self.dir = dir;
        if self.group.len() != 64
            || !self.group.bytes().all(|b| b.is_ascii_hexdigit())
            || self.recipients.is_empty()
            || self.recipients.len() > MAX_RECIPIENTS
            || self.recipients.windows(2).any(|p| p[0] >= p[1])
        {
            return Err(BAD);
        }
        for r in &self.recipients {
            if r.len() > 4096 || r.parse::<pq::Recipient>().map_err(|_| BAD)?.to_string() != *r {
                return Err(BAD);
            }
        }
        Ok(())
    }

    fn key(&self) -> Result<pq::Identity> {
        let local = identity(&self.dir)?;
        if !self.recipients.contains(&local.to_public().to_string()) {
            return fail("NOT_AN_ENCRYPTION_RECIPIENT");
        }
        Ok(local)
    }

    pub(in crate::sync) fn check_identity(&self) -> Result<()> {
        self.key().map(drop)
    }

    pub(in crate::sync) fn fingerprint(&self) -> Result<String> {
        Ok(digest(&encode(&(
            "mergesync/age-pq/1",
            &self.group,
            &self.recipients,
        ))?))
    }

    pub(in crate::sync) fn seal(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        let recipients = self
            .recipients
            .iter()
            .map(|r| r.parse::<pq::Recipient>().map_err(|_| BAD))
            .collect::<Result<Vec<_>>>()?;
        let enc =
            age::Encryptor::with_recipients(recipients.iter().map(|r| r as &dyn age::Recipient))
                .map_err(|_| BAD)?;
        let mut data = Vec::new();
        let mut writer = enc.wrap_output(&mut data)?;
        writer.write_all(bytes)?;
        writer.finish()?;
        // Never place even a temporary object on the target without a
        // working local identity and a verified encryption round trip.
        if self.open(&data)? != bytes {
            return fail("ENCRYPTION_VERIFY_FAILED");
        }
        Ok(data)
    }

    pub(in crate::sync) fn open(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        age::decrypt(&self.key()?, bytes).map_err(|_| Error::Sync("DECRYPTION_FAILED"))
    }
}

impl Profile {
    pub fn encryption_command(&mut self, args: &[&str]) -> Result<Value> {
        if self.require_uac {
            return fail("ENCRYPTED_PROTECTED_SETUP_UNSUPPORTED");
        }
        let dir = self.file.with_file_name("encryption");
        if args == ["status"] {
            return self.encryption_report();
        }
        if args == ["recipients"] {
            let policy = self.encryption.as_ref().ok_or(BAD)?;
            let entries: Vec<_> = policy
                .recipients
                .iter()
                .map(|r| json!({"recipient":r,"id":digest(r.as_bytes())}))
                .collect();
            return Ok(
                json!({"fingerprint":policy.fingerprint()?,"group":policy.group,"recipients":entries}),
            );
        }
        let _lock = self.lock_settings()?;
        if self.remote.is_some()
            || self.encryption.is_some()
            || self.signing.is_some()
            || self.state.join("journal.json").try_exists()?
        {
            return fail("FRESH_PROFILE_REQUIRED");
        }
        if args == ["keygen"] || matches!(args, ["reuse", _]) {
            if dir.try_exists()? {
                return fail("ENCRYPTION_KEY_EXISTS");
            }
            let key = if let ["reuse", previous] = args {
                let (project, file) = discover(Some(Path::new(previous)), false)?;
                let source = Self::read_profile(project, file)?;
                if source.require_uac || source.project == self.project {
                    return Err(BAD);
                }
                source.encryption.ok_or(BAD)?.key()?
            } else {
                pq::Identity::generate()
            };
            // Validate reuse before changing the profile. Record the intent
            // before writing a key so a lost directory cannot allow plaintext.
            if !self.encryption_pending {
                self.encryption_pending = true;
                self.persist(true)?;
            }
            let secret = key.to_string();
            exchange::create_private_file(&dir, KEY_FILE, secret.expose_secret().as_bytes())?;
            return self.encryption_report();
        }
        let (file, group) = match args {
            ["configure", file] => {
                let mut random = [0; 32];
                getrandom::fill(&mut random).map_err(|_| Error::Sync("ENCRYPTION_RANDOM"))?;
                (file, crate::exchange::snapshot::hex(&random))
            }
            ["configure", file, group] => (file, group.to_string()),
            _ => return Err(BAD),
        };
        let mut input = String::new();
        selection::open_single_file(Path::new(file))?
            .take(131073)
            .read_to_string(&mut input)?;
        if input.len() > 131072 {
            return Err(BAD);
        }
        let mut recipients: Vec<_> = input.lines().map(String::from).collect();
        recipients.sort();
        let mut policy = Encryption {
            group,
            recipients,
            dir: PathBuf::new(),
        };
        policy.bind(dir)?;
        policy.key()?;
        let fingerprint = policy.fingerprint()?;
        self.encryption_pending = false;
        self.encryption = Some(policy);
        self.persist(true)?;
        self.record_change("encryption.configure", Value::Null, json!(fingerprint))?;
        self.encryption_report()
    }

    fn encryption_report(&self) -> Result<Value> {
        let Some(policy) = &self.encryption else {
            let dir = self.file.with_file_name("encryption");
            let recipient = if dir.try_exists()? {
                Some(identity(&dir)?.to_public().to_string())
            } else {
                None
            };
            return Ok(
                json!({"configured":false,"pending":self.encryption_pending,"recipient":recipient}),
            );
        };
        Ok(
            json!({"configured":true,"recipient":policy.key()?.to_public().to_string(),
            "group":policy.group,"fingerprint":policy.fingerprint()?,
            "recipients":policy.recipients.len(),"mode":self.mode()}),
        )
    }
}
