//! Shared, closed wire format for sf and subfloord. Never return a parse
//! error, rejected bytes or arbitrary fields across the trust boundary.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use uuid::Uuid;

pub const MAX_BYTES: usize = 2048;
pub const RETENTION: i64 = 86_400;
pub const INVALID: &str = "Expected a complete, recent diagnostics export for this project. Check sf diagnostics import --help.";

pub fn now() -> i64 {
    std::time::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs() as i64
}

pub fn parse<T: DeserializeOwned + Serialize>(data: &[u8]) -> Option<T> {
    // The typed pass rejects duplicate or unrecognized keys. Require the
    // same JSON shape on output too. In particular serde accepts positional
    // arrays for structs, objects for unit variants and alternate UUID forms.
    let parsed = serde_json::from_slice::<T>(data).ok()?;
    (serde_json::to_value(&parsed).ok()? == serde_json::from_slice::<Value>(data).ok()?)
        .then_some(parsed)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Import {
    pub revision: Uuid,
    pub snapshot: Snapshot,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clear {
    pub revision: Uuid,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub project_id: Uuid,
    pub observed_at: i64,
    pub window_minutes: u8,
    pub version: String,
    pub availability: Availability,
    pub coverage: Coverage,
    pub errors: Counts,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    Up,
    Degraded,
    Down,
    Unknown,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Coverage {
    Complete,
    Partial,
    Reset,
    Unknown,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    timeout: i32,
    upstream: i32,
    database: i32,
    application: i32,
    other: i32,
}

impl Snapshot {
    pub fn valid(&self, project: Uuid, now: i64) -> bool {
        let mut v = self.version.split('.');
        let c = &self.errors;
        self.project_id == project
            && self.observed_at <= now
            && self.observed_at > now - RETENTION
            && (1..=60).contains(&self.window_minutes)
            && v.clone().count() == 3
            && v.all(|n| {
                (1..=4).contains(&n.len())
                    && (n == "0" || !n.starts_with('0'))
                    && n.bytes().all(|b| b.is_ascii_digit())
            })
            && [c.timeout, c.upstream, c.database, c.application, c.other]
                .iter()
                .all(|n| (0..=1_000_000).contains(n))
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Source {
    Imported,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Comparison {
    Empty,
    First,
    Coverage,
    Duration,
    Gap,
    Overlap,
    Comparable,
}

fn compare(
    current: Option<&Snapshot>,
    previous: Option<&Snapshot>,
) -> (Comparison, Option<Counts>) {
    let Some(c) = current else {
        return (Comparison::Empty, None);
    };
    let Some(p) = previous else {
        return (Comparison::First, None);
    };
    if c.coverage != Coverage::Complete || p.coverage != Coverage::Complete {
        return (Comparison::Coverage, None);
    }
    if c.window_minutes != p.window_minutes {
        return (Comparison::Duration, None);
    }
    let start = c.observed_at - i64::from(c.window_minutes) * 60;
    if start > p.observed_at {
        return (Comparison::Gap, None);
    }
    if start < p.observed_at {
        return (Comparison::Overlap, None);
    }
    let (a, b) = (&c.errors, &p.errors);
    (
        Comparison::Comparable,
        Some(Counts {
            timeout: a.timeout - b.timeout,
            upstream: a.upstream - b.upstream,
            database: a.database - b.database,
            application: a.application - b.application,
            other: a.other - b.other,
        }),
    )
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub project_id: Uuid,
    pub revision: Uuid,
    pub server_time: i64,
    source: Source,
    age_seconds: Option<i64>,
    pub current: Option<Snapshot>,
    pub previous: Option<Snapshot>,
    comparison: Comparison,
    delta: Option<Counts>,
}

impl Summary {
    pub fn new(
        project_id: Uuid,
        revision: Uuid,
        server_time: i64,
        current: Option<Snapshot>,
        previous: Option<Snapshot>,
    ) -> Option<Self> {
        if current
            .iter()
            .chain(&previous)
            .any(|s| !s.valid(project_id, server_time))
            || previous.as_ref().is_some_and(|p| {
                current
                    .as_ref()
                    .is_none_or(|c| c.observed_at <= p.observed_at)
            })
        {
            return None;
        }
        let (comparison, delta) = compare(current.as_ref(), previous.as_ref());
        Some(Self {
            project_id,
            revision,
            server_time,
            source: Source::Imported,
            age_seconds: current.as_ref().map(|c| server_time - c.observed_at),
            current,
            previous,
            comparison,
            delta,
        })
    }
}
