//! Model routing happens before each new assignment or authorized handoff. Only a selected
//! preset can authorize a fallback. An in-flight turn is never restarted.
use super::{Lead, Policy, presets::families, probe};
use crate::{Api, App, bad, conflict};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex},
};
use uuid::Uuid;

// Store the few numerical fields providers advertise. Never persist an
// account object, credentials, billing details or the raw event.
async fn store(
    tx: &mut Transaction<'_, Postgres>,
    login: &str,
    provider: &str,
    windows: &Value,
) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO rate_windows(login,provider,bucket,minutes,used,reset_at)
        SELECT DISTINCT ON (w.bucket,coalesce(w.minutes,0))
              $1,$2,w.bucket,coalesce(w.minutes,0),w.used,w.reset
          FROM jsonb_to_recordset($3) AS w(bucket text,minutes int,used double precision,reset bigint)
          WHERE w.used IS NOT NULL ORDER BY w.bucket,coalesce(w.minutes,0),w.used DESC
        ON CONFLICT (login,provider,bucket,minutes) DO UPDATE SET used=excluded.used,
              reset_at=excluded.reset_at,checked_at=excluded.checked_at")
        .bind(login).bind(provider).bind(windows).execute(&mut **tx).await?;
    Ok(())
}

// A provider can report many progress events between two readings. Keep
// only the newest sanitized reading for each distinct window, independently
// of the intentionally lossy channel used for comments and UI progress.
#[derive(Default, Clone)]
pub(crate) struct Readings(Arc<Mutex<Batch>>);

#[derive(Default)]
struct Batch {
    windows: BTreeMap<(String, u64), Value>,
    overflow: bool,
}

impl Readings {
    pub fn update(&self, rows: Option<Value>) {
        let Some(Value::Array(rows)) = rows else {
            return;
        };
        let mut batch = self.0.lock().unwrap();
        for row in rows {
            let Some(name) = row["bucket"].as_str() else {
                continue;
            };
            if !row["used"].is_number() {
                continue;
            }
            let key = (name.to_owned(), row["minutes"].as_u64().unwrap_or_default());
            if batch.windows.len() >= 256 && !batch.windows.contains_key(&key) {
                batch.overflow = true;
            } else {
                batch.windows.insert(key, row);
            }
        }
    }

    pub async fn flush(&self, app: &App, login: &str, provider: &str) -> anyhow::Result<()> {
        let batch = std::mem::take(&mut *self.0.lock().unwrap());
        if !batch.windows.is_empty() {
            let windows = Value::Array(batch.windows.into_values().collect());
            let mut tx = app.db.begin().await?;
            store(&mut tx, login, provider, &windows).await?;
            tx.commit().await?;
        }
        anyhow::ensure!(!batch.overflow, "Provider reported too many usage windows");
        Ok(())
    }
}

pub fn codex(params: &Value) -> Option<Value> {
    let rows = probe::windows(params);
    (!rows.is_empty()).then_some(Value::Array(rows))
}

// Claude Code 2.1 reports every window in `unifiedWindows`, each with its own
// utilization (0..=1), status and reset. Older CLIs sent one top-level reading.
// Record only what a window states; unknown names and malformed entries are
// skipped rather than guessed.
fn claude_window(bucket: &str, info: &Value) -> Option<Value> {
    let minutes = match bucket {
        "five_hour" => 300,
        "seven_day" | "seven_day_opus" | "seven_day_sonnet" => 10080,
        "claude" => 0,
        _ => return None,
    };
    let used = match info["status"].as_str()? {
        "rejected" => 100.0,
        "allowed" | "allowed_warning" => {
            info["utilization"]
                .as_f64()
                .filter(|n| (0.0..=1.0).contains(n))?
                * 100.0
        }
        _ => return None,
    };
    let reset = info["resetsAt"]
        .as_u64()
        .filter(|n| *n > 0 && *n < 253402300800);
    Some(json!({"bucket":bucket,"minutes":minutes,"used":used,"reset":reset}))
}

pub fn claude(frame: &Value) -> Option<Value> {
    let info = &frame["rate_limit_info"];
    let mut rows: Vec<Value> = info["unifiedWindows"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(bucket, window)| claude_window(bucket, window))
        .collect();
    if rows.is_empty() {
        let bucket = info["rateLimitType"].as_str().unwrap_or("claude");
        rows.extend(claude_window(bucket, info));
    }
    (!rows.is_empty()).then_some(Value::Array(rows))
}

pub(super) async fn refresh(
    app: &App,
    login: &str,
    home: Option<&Path>,
    enrollment: Option<&families::Snapshot>,
) -> Api<Value> {
    let (cache, mut tx) = inspect(app, login, home, false).await?;
    // Reserve checks need only quota windows. Only an explicit refresh
    // supplies a snapshot and may update the catalog and opted-in presets.
    let receipt = if let Some(snapshot) = enrollment {
        families::apply(&mut tx, login, snapshot, &cache["models"]).await?
    } else {
        Value::Null
    };
    tx.commit().await?;
    Ok(receipt)
}

/// Read this login's Codex windows again. It costs no usage; a failed read
/// leaves the stored ones.
pub(crate) async fn read_again(app: &App, login: &str) {
    if let Ok(home) = crate::connections::profile(app, login).await {
        let _ = refresh(app, login, home.as_deref(), None).await;
    }
}

/// One bounded Codex probe under the harness permit. Quota windows are
/// stored in the returned transaction. A model list waits for a running
/// probe instead of failing, since it serves a form rather than a dispatch.
pub(super) async fn inspect<'a>(
    app: &'a App,
    login: &str,
    home: Option<&Path>,
    wait: bool,
) -> Api<(Value, Transaction<'a, Postgres>)> {
    let _cli = app
        .harness
        .try_read()
        .map_err(|_| conflict("A CLI update is running. Retry after it finishes."))?;
    if !crate::harness_updates::ready(app, "codex").await {
        return Err(conflict(
            "Check the Codex installation before refreshing models.",
        ));
    }
    static PROBES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _permit = if wait {
        tokio::time::timeout(std::time::Duration::from_secs(12), PROBES.acquire())
            .await
            .ok()
            .and_then(Result::ok)
    } else {
        PROBES.try_acquire().ok()
    }
    .ok_or_else(|| conflict("A Codex refresh is already running."))?;
    let cache=probe::inspect(&app.cfg.codex,home).await.map_err(|_|bad(
        "Couldn’t read Codex. Check your CLI login on this server. Previous readings are unchanged."))?;
    let mut tx = app.db.begin().await?;
    store(&mut tx, login, "codex", &cache["windows"]).await?;
    Ok((cache, tx))
}

#[derive(sqlx::FromRow)]
struct Reading {
    bucket: String,
    used: f64,
    recent: bool,
    known_reset: bool,
}

#[derive(Debug, PartialEq)]
enum Capacity {
    Reserved,
    Below,
    Unknown,
}

/// `at` is the owner's reserve: the percent of a window that holds new work.
fn capacity(lead: &Lead, readings: &[Reading], at: f64) -> Capacity {
    let model = lead
        .model
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut result = Capacity::Unknown;
    for window in readings {
        let applicable = match (lead.provider.as_str(), window.bucket.as_str()) {
            ("codex", "codex") => true,
            ("codex", bucket) => model.eq_ignore_ascii_case(bucket),
            ("claude", "seven_day_opus") => model.is_empty() || model.contains("opus"),
            ("claude", "seven_day_sonnet") => model.is_empty() || model.contains("sonnet"),
            ("claude", _) => true,
            _ => false,
        };
        if !applicable {
            continue;
        }
        // Retain a known reserve to the end of its window. Do not spend on a
        // stale low reading, or infer any headroom from a missing window.
        if window.used >= at && (window.known_reset || window.recent) {
            return Capacity::Reserved;
        }
        if window.recent && window.used < at {
            result = Capacity::Below
        }
    }
    result
}

async fn check(app: &App, login: &str, home: Option<&Path>, lead: &Lead) -> sqlx::Result<Capacity> {
    if lead.provider == "codex" {
        // A failed probe never erases a known active reserve.
        let _ = refresh(app, login, home, None).await;
    }
    stored(app, login, lead).await
}

async fn stored(app: &App, login: &str, lead: &Lead) -> sqlx::Result<Capacity> {
    let readings=sqlx::query_as::<_,Reading>(
        "SELECT bucket,used,checked_at>=now()-interval '5 minutes' AS recent,
          reset_at IS NOT NULL AS known_reset FROM rate_windows
         WHERE login=$1 AND provider=$2 AND (reset_at IS NULL OR reset_at>extract(epoch FROM now()))")
        .bind(login).bind(&lead.provider).fetch_all(&app.db).await?;
    let at = percent(app).await?;
    Ok(capacity(lead, &readings, f64::from(at)))
}

async fn percent(app: &App) -> sqlx::Result<i32> {
    Ok(crate::limits::Limits::read(&app.db).await?.reserve)
}

/// Whether a stored, current reading puts `lead` at the reserve. Never
/// probes: research reads only what earlier probes and turns recorded.
pub(crate) async fn reserved(app: &App, login: &str, lead: &Lead) -> sqlx::Result<bool> {
    Ok(stored(app, login, lead).await? == Capacity::Reserved)
}

/// Work met the reserve with no other lead. True when a person approved
/// going over; otherwise it is marked so a person can.
async fn held(app: &App, run: Uuid) -> sqlx::Result<bool> {
    if crate::limits::approved(app, run).await? {
        return Ok(true);
    }
    crate::limits::held(app, run).await?;
    Ok(false)
}

// The standing maintenance lead does not authorize a substitution. Keep
// the normal primary behavior for unknown usage, but honor the reserve for
// each DEV launch, including a repair after new readings from review.
pub(crate) async fn maintenance_available(
    app: &App,
    login: &str,
    home: Option<&Path>,
    lead: &Lead,
    run: Uuid,
) -> sqlx::Result<bool> {
    Ok(check(app, login, home, lead).await? != Capacity::Reserved || held(app, run).await?)
}

/// The first lead of a preset, or of a role's default row, that can run now
/// and is below the reserve. One that is signed out or at the reserve gives
/// way to the next.
pub async fn choose(
    app: &App,
    login: &str,
    home: Option<&Path>,
    policy: Policy,
    needs_jobs: bool,
    run: Uuid,
) -> sqlx::Result<(Option<Lead>, String)> {
    use super::defaults::{CONNECT, name, reachable, usable};
    let at = percent(app).await?;
    let Policy { primary, fallback } = &policy;
    let mut passed = None;
    let mut full = None;
    let mut unknown = false;
    for (n, lead) in std::iter::once(primary).chain(fallback.leads()).enumerate() {
        if needs_jobs && lead.provider != "codex" {
            continue;
        }
        // A saved preset may name a model its CLI does not list.
        let ready = if fallback.standard {
            usable(app, login, home, lead).await
        } else {
            reachable(app, login, home, lead).await
        };
        let why = if ready {
            match check(app, login, home, lead).await? {
                Capacity::Reserved => {
                    full.get_or_insert_with(|| lead.clone());
                    format!("{} is at {at}% usage or more.", name(lead))
                }
                Capacity::Unknown if n > 0 && !unread(lead, fallback) => {
                    unknown = true;
                    format!("{} has no current usage reading.", name(lead))
                }
                Capacity::Unknown
                    if n == 0 && !fallback.standard && lead.provider != "opencode" =>
                {
                    return Ok((
                        Some(lead.clone()),
                        "Primary usage unavailable. Kept the chosen lead.".into(),
                    ));
                }
                _ => {
                    let reason = passed.map_or_else(String::new, |why| {
                        let kind = if fallback.standard {
                            "default"
                        } else {
                            "fallback"
                        };
                        format!("{why} Using {}, the next {kind}.", name(lead))
                    });
                    return Ok((Some(lead.clone()), reason));
                }
            }
        } else {
            format!("{} is not available.", name(lead))
        };
        passed.get_or_insert(why);
    }
    let Some(full) = full else {
        let why = if fallback.standard {
            CONNECT.into()
        } else {
            format!(
                "{} No fallback can run now. Check Settings → Connections or choose another model.",
                passed.unwrap_or_default()
            )
        };
        return Ok((None, why));
    };
    if held(app, run).await? {
        return Ok((Some(full), over(at)));
    }
    let what = if needs_jobs {
        format!("Codex usage is at {at}% or more. The job follow-up requires Codex.")
    } else if unknown {
        format!(
            "Primary usage reached {at}% and fallback usage is unknown. Go over, or choose another lead."
        )
    } else {
        format!(
            "Every {} is at {at}% usage or more, or not available. Go over, choose another model or wait for a reset.",
            if fallback.standard {
                "default model for this role"
            } else {
                "model of this preset"
            }
        )
    };
    Ok((None, what))
}

/// Whether a fallback may run without a usage reading: the person allowed
/// it, or its provider never reports one.
fn unread(lead: &Lead, fallback: &super::Fallback) -> bool {
    fallback.allow_unknown || lead.provider == "opencode"
}

fn over(at: i32) -> String {
    format!("Usage is past {at}%. You approved going over.")
}

// An in-flight lead can report a reserve before a probe catches up.
// Never let a probe erase that hold in the same consultation.
async fn helper_check(
    app: &App,
    login: &str,
    home: Option<&Path>,
    lead: &Lead,
) -> sqlx::Result<Capacity> {
    let known = stored(app, login, lead).await?;
    if known == Capacity::Reserved || lead.provider != "codex" {
        return Ok(known);
    }
    check(app, login, home, lead).await
}

pub(crate) async fn helper(
    app: &App,
    login: &str,
    home: Option<&Path>,
    primary: Lead,
    fallback: Option<super::Fallback>,
    run: Uuid,
) -> sqlx::Result<(Option<Lead>, String)> {
    let at = percent(app).await?;
    match helper_check(app, login, home, &primary).await? {
        Capacity::Below => return Ok((Some(primary), String::new())),
        Capacity::Unknown => {
            return Ok((
                Some(primary),
                "Primary usage unavailable. Kept the chosen helper.".into(),
            ));
        }
        Capacity::Reserved => {}
    }
    let mut reason = format!("The selected helper reached {at}% usage.");
    // Helpers run on Codex or Claude Code.
    let ask = fallback.as_ref().is_some_and(|f| !f.allow_unknown);
    let leads: Vec<Lead> = fallback.iter().flat_map(|f| f.leads()).cloned().collect();
    for lead in leads.into_iter().filter(|l| l.provider != "opencode") {
        match helper_check(app, login, home, &lead).await? {
            Capacity::Reserved => {}
            Capacity::Unknown if ask => {
                reason = format!("Primary usage reached {at}% and fallback usage is unknown.");
            }
            capacity => {
                let how = if capacity == Capacity::Unknown {
                    " with unknown usage, as configured"
                } else {
                    ""
                };
                return Ok((
                    Some(lead),
                    format!("Primary usage reached {at}%. Using your fallback{how}."),
                ));
            }
        }
    }
    if crate::limits::approved(app, run).await? {
        return Ok((Some(primary), over(at)));
    }
    Ok((None, reason))
}

// A login check can take several seconds. The selected fallback still
// needs a current applicable reading unless the operator waived it.
pub(crate) async fn helper_hold(
    app: &App,
    login: &str,
    lead: &Lead,
    fallback: Option<&super::Fallback>,
    run: Uuid,
) -> sqlx::Result<Option<String>> {
    if crate::limits::approved(app, run).await? {
        return Ok(None);
    }
    let at = percent(app).await?;
    Ok(match stored(app, login, lead).await? {
        Capacity::Reserved => Some(format!("The selected helper reached {at}% usage.")),
        Capacity::Unknown
            if fallback.is_some_and(|f| f.leads().any(|l| l == lead) && !unread(lead, f)) =>
        {
            Some("The fallback no longer has a current usage reading.".into())
        }
        _ => None,
    })
}

pub async fn route(
    app: &App,
    run: Uuid,
    login: &str,
    home: Option<&Path>,
    policy: Policy,
    needs_jobs: bool,
) -> sqlx::Result<Option<Lead>> {
    let (choice, reason) = choose(app, login, home, policy, needs_jobs, run).await?;
    if reason.is_empty() {
        return Ok(choice);
    }
    if let Some(lead) = &choice {
        sqlx::query("UPDATE runs SET provider=$2,model=$3,effort=$4,route_reason=$5 WHERE id=$1 AND NOT cancel_requested")
            .bind(run).bind(&lead.provider).bind(&lead.model).bind(&lead.effort).bind(&reason).execute(&app.db).await?;
    } else {
        sqlx::query("UPDATE runs SET route_reason=$2,progress=CASE WHEN cancel_requested THEN 'Cancelled' ELSE $2 END,
             status=CASE WHEN cancel_requested THEN 'cancelled' ELSE 'blocked' END,finished_at=now()
             WHERE id=$1 AND status='running'").bind(run).bind(&reason).execute(&app.db).await?;
    }
    app.private_changed(login);
    Ok(choice)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalescing_preserves_the_latest_valid_reading_for_each_window() {
        let readings = Readings::default();
        for used in [9., 94.] {
            readings.update(Some(
                json!([{"bucket":"five_hour","minutes":300,"used":used}]),
            ));
        }
        readings.update(Some(json!([
            {"bucket":"seven_day","minutes":10080,"used":13.},
            {"bucket":"five_hour","minutes":300,"used":null}
        ])));
        let batch = readings.0.lock().unwrap();
        assert_eq!(batch.windows.len(), 2);
        assert_eq!(batch.windows[&("five_hour".into(), 300)]["used"], 94.);
        assert_eq!(batch.windows[&("seven_day".into(), 10080)]["used"], 13.);
    }

    // Captured from Claude Code 2.1.353 (stream-json rate_limit_event), ids omitted.
    fn real_frame() -> Value {
        json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1798430400,
        "rateLimitType":"seven_day","overageStatus":"rejected","overageDisabledReason":"out_of_credits",
        "isUsingOverage":false,"unifiedWindows":{"seven_day":{"utilization":0.02,"resetsAt":1798430400,
        "status":"allowed"}},"usageScopes":{"others":{"264d05e766ec":{"utilization":0.01,
        "resets_at":1798430400,"at_limit":false}}}}})
    }

    #[test]
    fn real_claude_frame_records_the_unified_window() {
        let data = claude(&real_frame()).unwrap();
        assert_eq!(
            data,
            json!([{"bucket":"seven_day","minutes":10080,"used":2.0,"reset":1798430400}])
        );
        assert!(!data.to_string().contains("264d05e766ec"));
    }

    #[test]
    fn every_known_unified_window_is_recorded_with_its_own_status_and_reset() {
        let mut frame = real_frame();
        frame["rate_limit_info"]["unifiedWindows"] = json!({
            "five_hour":{"utilization":0.5,"resetsAt":1798000000,"status":"allowed_warning"},
            "seven_day":{"utilization":0.25,"resetsAt":1798430400,"status":"allowed"},
            "seven_day_opus":{"status":"rejected","resetsAt":1798430500},
            "seven_day_sonnet":{"utilization":1.5,"status":"allowed"},
            "overage":{"utilization":0.1,"status":"allowed"},
            "seven_day_cowork":"junk"});
        let data = claude(&frame).unwrap();
        let rows = data.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        let row = |b: &str| rows.iter().find(|r| r["bucket"] == b).unwrap();
        assert_eq!(row("five_hour")["used"], 50.0);
        assert_eq!(row("five_hour")["minutes"], 300);
        assert_eq!(row("seven_day")["used"], 25.0);
        assert_eq!(row("seven_day_opus")["used"], 100.0);
        assert_eq!(row("seven_day_opus")["reset"], 1798430500);
    }

    #[test]
    fn legacy_top_level_reading_and_malformed_frames() {
        let legacy = json!({"rate_limit_info":{"status":"allowed","utilization":0.3,
            "rateLimitType":"five_hour","resetsAt":1900000000}});
        assert_eq!(
            claude(&legacy).unwrap(),
            json!([{"bucket":"five_hour","minutes":300,"used":30.0,"reset":1900000000}])
        );
        let rejected = json!({"rate_limit_info":{"status":"rejected","rateLimitType":"seven_day"}});
        assert_eq!(claude(&rejected).unwrap()[0]["used"], 100.0);
        // Missing, mistyped or unknown values record nothing.
        for frame in [
            json!({}),
            json!({"rate_limit_info":null}),
            json!({"rate_limit_info":{"status":"allowed","rateLimitType":"seven_day","unifiedWindows":[]}}),
            json!({"rate_limit_info":{"status":"allowed","unifiedWindows":{"seven_day":{"status":"allowed"}}}}),
            json!({"rate_limit_info":{"unifiedWindows":{"seven_day":{"utilization":0.1}}}}),
            json!({"rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":-0.1,"status":"allowed"}}}}),
            json!({"rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":"0.1","status":"allowed"}}}}),
            json!({"rate_limit_info":{"status":"allowed","utilization":0.1,"rateLimitType":"mystery"}}),
        ] {
            assert!(claude(&frame).is_none(), "{frame}");
        }
    }

    #[test]
    fn only_observed_fields_and_applicable_windows() {
        let data = claude(
            &json!({"rate_limit_info":{"status":"allowed_warning","utilization":0.92,
            "rateLimitType":"seven_day_opus","resetsAt":1900000000,"secret":"omit"}}),
        )
        .unwrap();
        assert_eq!(data[0]["used"], 92.0);
        assert!(!data.to_string().contains("secret"));
        assert!(claude(&json!({"rate_limit_info":{"status":"allowed"}})).is_none());
        let lead = Lead {
            provider: "claude".into(),
            model: Some("sonnet".into()),
            effort: None,
        };
        let row = |bucket: &str, used, recent, known_reset| Reading {
            bucket: bucket.into(),
            used,
            recent,
            known_reset,
        };
        assert_eq!(
            capacity(&lead, &[row("seven_day_opus", 97., true, true)], 90.),
            Capacity::Unknown
        );
        assert_eq!(
            capacity(&lead, &[row("five_hour", 89.9, true, true)], 90.),
            Capacity::Below
        );
        assert_eq!(
            capacity(&lead, &[row("seven_day", 90., false, true)], 90.),
            Capacity::Reserved
        );
        assert_eq!(
            capacity(&lead, &[row("seven_day", 80., false, true)], 90.),
            Capacity::Unknown
        );
    }

    #[test]
    fn the_owner_moves_the_reserve() {
        let lead = Lead {
            provider: "codex".into(),
            model: None,
            effort: None,
        };
        let used = [Reading {
            bucket: "codex".into(),
            used: 92.,
            recent: true,
            known_reset: true,
        }];
        assert_eq!(capacity(&lead, &used, 90.), Capacity::Reserved);
        assert_eq!(capacity(&lead, &used, 95.), Capacity::Below);
        assert_eq!(capacity(&lead, &used, 50.), Capacity::Reserved);
    }
}
