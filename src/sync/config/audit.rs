//! Low-volume, private record of profile changes. Never a source of trust.
use super::*;
use serde_json::{Value, json};
const INVALID: Error = Error::Sync("INVALID_LOCAL_AUDIT");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Log {
    schema: u32,
    events: Vec<Event>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    at: chrono::DateTime<chrono::Utc>,
    version: String,
    operation: String,
    project: String,
    local_key: Option<String>,
    archive: Option<String>,
    before: Value,
    after: Value,
}

impl Profile {
    fn local_events(&self) -> Result<Log> {
        if self.require_uac {
            return fail("PROTECTED_IDENTITY_UNSUPPORTED");
        }
        let dir = self.file.parent().ok_or(Error::UnsafePath)?;
        if !marker(dir, "audit.json")? {
            return Ok(Log {
                schema: 1,
                events: Vec::new(),
            });
        }
        let log: Log =
            serde_json::from_slice(&read(&dir.join("audit.json"))?).map_err(|_| INVALID)?;
        if log.schema != 1 {
            return Err(INVALID);
        }
        Ok(log)
    }

    pub fn audit(&self) -> Result<Value> {
        let log = self.local_events()?;
        Ok(json!({"verification":"local_unsigned","schema":log.schema,"events":log.events}))
    }

    // Called with the settings lock held, only after the actual change. A
    // broken log must never prevent revocation or trigger a repeated rotation.
    pub(super) fn record_change(&self, operation: &str, before: Value, after: Value) -> Result<()> {
        if before == after {
            return Ok(());
        }
        let append = || -> Result<()> {
            let mut log = self.local_events()?;
            log.events.push(Event {
                at: chrono::Utc::now(),
                version: env!("CARGO_PKG_VERSION").into(),
                operation: operation.into(),
                project: self.id.clone(),
                local_key: self.signing.as_ref().map(|p| p.public_key.clone()),
                archive: self.signing.as_ref().map(|p| p.archive.clone()),
                before,
                after,
            });
            let bytes = serde_json::to_vec_pretty(&log).map_err(|_| INVALID)?;
            save(&self.file.with_file_name("audit.json"), &bytes, true)?;
            Ok(())
        };
        append().map_err(|_| Error::Sync("AUDIT_WRITE_FAILED_AFTER_CHANGE"))
    }
}
