//! History is ordered by revision, independent of clock skew between clients.
use super::*;
use chrono::{DateTime, Duration, NaiveDate, Utc};

type Instant = DateTime<Utc>;
const BAD: Error = Error::Sync("INVALID_HISTORY_QUERY");

#[derive(Serialize)]
pub struct HistoryEntry {
    pub revision: usize,
    pub commit: String,
    pub mode: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signer: Option<String>,
    pub captured_at: Instant,
    pub published_at: Option<Instant>,
}

impl Revision {
    pub(super) fn entry(&self, legacy: Option<&Repository>) -> Result<HistoryEntry> {
        let captured_at = match self.captured_at {
            Some(t) => t,
            None => legacy.ok_or(INVALID)?.capture_time(&self.source)?,
        };
        Ok(HistoryEntry {
            revision: self.revision,
            commit: self.commit.clone(),
            mode: self.mode.clone(),
            signer: self.proof.as_ref().map(|proof| proof.signer.clone()),
            captured_at,
            published_at: self.published_at,
        })
    }
}

#[derive(Default, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum TimeField {
    #[default]
    CapturedAt,
    PublishedAt,
}

#[derive(Default, Deserialize, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct HistoryQuery {
    pub since: Option<String>,
    pub until: Option<String>,
    pub last: Option<String>,
    pub limit: Option<usize>,
    pub time_field: TimeField,
}

fn boundary(value: &str, upper: bool) -> Result<Instant> {
    if value.len() == 10 {
        let day = NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| BAD)?;
        let day = if upper {
            day.succ_opt().ok_or(BAD)?
        } else {
            day
        };
        return Ok(day.and_hms_opt(0, 0, 0).ok_or(BAD)?.and_utc());
    }
    DateTime::parse_from_rfc3339(value)
        .map(|t| t.to_utc())
        .map_err(|_| BAD)
}

fn duration(value: &str) -> Result<Duration> {
    let s = value.trim();
    let (n, unit) = s.split_at(s.bytes().take_while(u8::is_ascii_digit).count());
    let scale = match unit.trim().to_ascii_lowercase().as_str() {
        "m" | "minute" | "minutes" => 60,
        "h" | "hour" | "hours" => 3600,
        "d" | "day" | "days" => 86400,
        "w" | "week" | "weeks" => 604800,
        _ => return Err(BAD),
    };
    n.parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .and_then(|n| n.checked_mul(scale))
        .and_then(Duration::try_seconds)
        .ok_or(BAD)
}

impl HistoryQuery {
    fn bounds(&self, now: Instant) -> Result<(Option<Instant>, Option<Instant>)> {
        if self.limit == Some(0) {
            return Err(BAD);
        }
        if let Some(last) = &self.last {
            if self.since.is_some() || self.until.is_some() {
                return Err(BAD);
            }
            let start = now.checked_sub_signed(duration(last)?).ok_or(BAD)?;
            return Ok((
                Some(start),
                now.checked_add_signed(Duration::nanoseconds(1)),
            ));
        }
        let start = self
            .since
            .as_deref()
            .map(|s| boundary(s, false))
            .transpose()?;
        let end = self
            .until
            .as_deref()
            .map(|s| boundary(s, true))
            .transpose()?;
        if matches!((start,end),(Some(a),Some(b)) if a>=b) {
            return Err(BAD);
        }
        Ok((start, end))
    }

    pub fn validate(&self) -> Result<()> {
        self.bounds(Utc::now()).map(|_| ())
    }
}

impl Client<'_> {
    pub fn history(&self) -> Result<Vec<HistoryEntry>> {
        self.query_history(&HistoryQuery::default())
    }

    pub fn query_history(&self, q: &HistoryQuery) -> Result<Vec<HistoryEntry>> {
        let (start, end) = q.bounds(Utc::now())?;
        let (generation, history) = self.checked_timeline()?;
        let store = Store {
            signing: self.signing,
            path: self.target,
            id: self.id,
        };
        // Legacy manifests lack timestamps. Import their verified prefix into
        // a private repository without touching the active journal or Git refs.
        let scratch;
        let repo;
        let legacy = if let Some(last) = history.iter().rposition(|r| r.schema == 1) {
            scratch = config::history_scratch(self)?;
            repo = Repository(scratch.path());
            repo.init()?;
            store.download(&generation, &repo, &history[..=last], 0)?;
            store.verify(&generation, &history[last + 1..])?;
            Some(&repo)
        } else {
            store.verify(&generation, &history)?;
            None
        };
        let mut results = Vec::new();
        for r in history.iter().rev() {
            let entry = r.entry(legacy)?;
            let t = match q.time_field {
                TimeField::CapturedAt => Some(entry.captured_at),
                TimeField::PublishedAt => entry.published_at,
            };
            if start.is_some_and(|s| t.is_none_or(|t| t < s))
                || end.is_some_and(|e| t.is_none_or(|t| t >= e))
            {
                continue;
            }
            results.push(entry);
            if Some(results.len()) == q.limit {
                break;
            }
        }
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_offsets_and_elapsed_weeks() {
        let now = boundary("2026-03-30T01:00:00+02:00", false).unwrap();
        assert_eq!(now, boundary("2026-03-29T23:00:00Z", false).unwrap());
        let query = HistoryQuery {
            last: Some("2 weeks".into()),
            ..Default::default()
        };
        assert_eq!(
            query.bounds(now).unwrap().0,
            Some(boundary("2026-03-15T23:00:00Z", false).unwrap())
        );
        assert_eq!(
            boundary("2024-02-29", true).unwrap(),
            boundary("2024-03-01", false).unwrap()
        );
    }
}
