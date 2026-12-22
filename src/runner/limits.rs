//! A provider's usage or rate limit ends a turn without failing the work.
//! Runners return these typed endings; reviewed work pauses or moves to a
//! fallback, and a single turn reports when the limit resets.
use std::{fmt, time::SystemTime};

/// A turn ended at a provider's usage or rate limit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Limited {
    /// codex, claude or opencode
    pub provider: String,
    /// When the limit resets, in Unix seconds, when the provider said so.
    pub reset_at: Option<i64>,
}

impl Limited {
    pub(crate) fn error(provider: &str, reset_at: Option<i64>) -> anyhow::Error {
        anyhow::Error::new(Self {
            provider: provider.into(),
            reset_at,
        })
    }
}

impl fmt::Display for Limited {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} hit a usage limit", provider_name(&self.provider))?;
        match self.reset_at {
            Some(at) => write!(f, " until {}.", clock(at)),
            None => f.write_str(". The reset time is unknown."),
        }
    }
}

impl std::error::Error for Limited {}

/// The operator stopped a running step to continue it on another model.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Switched;

impl fmt::Display for Switched {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("You stopped this step to continue it on another model.")
    }
}

impl std::error::Error for Switched {}

/// How a step ended without failing: at a limit, or by the operator's switch.
pub(crate) enum Interruption {
    Limit(Limited),
    Switch,
}

pub(crate) fn interruption(error: &anyhow::Error) -> Option<Interruption> {
    if let Some(limit) = error.downcast_ref::<Limited>() {
        return Some(Interruption::Limit(limit.clone()));
    }
    error
        .downcast_ref::<Switched>()
        .map(|_| Interruption::Switch)
}

pub(crate) fn provider_name(provider: &str) -> &str {
    match provider {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        other => other,
    }
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The latest reset among windows a reading reports as fully used.
pub(crate) fn full_reset(rows: &serde_json::Value) -> Option<i64> {
    rows.as_array()?
        .iter()
        .filter(|row| row["used"].as_f64().is_some_and(|used| used >= 100.0))
        .filter_map(|row| row["reset"].as_i64())
        .max()
}

/// A reset time for one line of text: "14:05 UTC", or "24 Dec 14:05 UTC"
/// when it is not within the next day.
pub(crate) fn clock(at: i64) -> String {
    let time = format!(
        "{:02}:{:02} UTC",
        at.rem_euclid(86400) / 3600,
        at.rem_euclid(3600) / 60
    );
    if (0..86400).contains(&(at - now())) {
        return time;
    }
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = at.div_euclid(86400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!("{day} {} {time}", MONTHS[(month - 1) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_limit_reads_as_one_line_with_its_reset() {
        let soon = now() + 3600;
        let line = Limited {
            provider: "claude".into(),
            reset_at: Some(soon),
        }
        .to_string();
        assert!(
            line.starts_with("Claude Code hit a usage limit until ") && line.ends_with(" UTC.")
        );
        assert!(!line.contains("Dec") || soon - now() >= 86400);
        let unknown = Limited {
            provider: "codex".into(),
            reset_at: None,
        };
        assert_eq!(
            unknown.to_string(),
            "Codex hit a usage limit. The reset time is unknown."
        );
        // 2026-12-24 14:05:00 UTC, far from any test clock.
        assert_eq!(clock(1_798_121_100), "24 Dec 14:05 UTC");
        let typed = Limited::error("codex", None);
        assert!(matches!(
            interruption(&typed.context("No verified response")),
            Some(Interruption::Limit(l)) if l.provider == "codex"
        ));
        assert!(interruption(&anyhow::anyhow!("other")).is_none());
    }

    #[test]
    fn only_a_fully_used_window_gives_the_reset() {
        let rows =
            json!([{"used":40.0,"reset":10},{"used":100.0,"reset":30},{"used":100.0,"reset":20}]);
        assert_eq!(full_reset(&rows), Some(30));
        assert_eq!(full_reset(&json!([{"used":99.0,"reset":5}])), None);
    }
}
