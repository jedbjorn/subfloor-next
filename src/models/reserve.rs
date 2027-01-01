//! Model routing happens before each new assignment or authorized handoff. Only a selected
//! preset can authorize a fallback. An in-flight turn is never restarted.
use super::{Lead, Policy, fresh, next::Known, presets::families, probe};
use crate::{
    Api, App, bad,
    changes::{About, What},
    conflict, connections,
};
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

/// Claude models that can have a weekly window of their own.
const FAMILIES: [&str; 4] = ["fable", "opus", "sonnet", "haiku"];

/// The windows in a `get_usage` answer, in the same rows: the plan's own two
/// and the weekly ones of single models. Percentages here are 0 to 100.
fn claude_usage(reply: &Value) -> Vec<Value> {
    let limits = &reply["rate_limits"];
    let row = |bucket: &str, window: &Value| {
        let used = window["utilization"]
            .as_f64()
            .filter(|n| (0.0..=100.0).contains(n))?;
        let reset = window["resets_at"].as_str().and_then(connections::rfc3339);
        let minutes = if bucket == "five_hour" { 300 } else { 10080 };
        Some(json!({"bucket":bucket,"minutes":minutes,"used":used,"reset":reset}))
    };
    let own = [
        "five_hour",
        "seven_day",
        "seven_day_opus",
        "seven_day_sonnet",
    ]
    .into_iter()
    .filter_map(|bucket| row(bucket, &limits[bucket]));
    let scoped = limits["model_scoped"].as_array().into_iter().flatten();
    own.chain(scoped.filter_map(|window| {
        let name = window["display_name"].as_str()?.to_ascii_lowercase();
        let family = FAMILIES.into_iter().find(|f| *f == name)?;
        row(&format!("seven_day_{family}"), window)
    }))
    .collect()
}

/// Read this login's Claude Code windows again, without a turn. False when
/// it gave none, as for an API key. The stored ones stay then.
pub(super) async fn read_claude(app: &App, login: &str, home: Option<&Path>) -> Api<bool> {
    static CLAUDE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _one = CLAUDE.acquire().await;
    let busy = || conflict("A CLI update is running. Retry after it finishes.");
    let _cli = app.harness.try_read().map_err(|_| busy())?;
    if !crate::harness_updates::ready(app, "claude").await {
        return Err(busy());
    }
    let time = std::time::Duration::from_secs(20);
    let reply = tokio::time::timeout(time, super::catalog::usage(&app.cfg.claude, home))
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| conflict(super::USAGE_READ_FAILED))?;
    let windows = claude_usage(&reply);
    if windows.is_empty() {
        return Ok(false);
    }
    let mut tx = app.db.begin().await?;
    store(&mut tx, login, "claude", &Value::Array(windows)).await?;
    tx.commit().await?;
    Ok(true)
}

pub(super) async fn refresh(
    app: &App,
    login: &str,
    home: Option<&Path>,
    enrollment: Option<&families::Snapshot>,
) -> Api<(Value, Value)> {
    // A refresh someone asked for waits for a background reading, but a
    // second one beside it is refused at once.
    static ASKED: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _asked = match enrollment {
        Some(_) => Some(
            ASKED
                .try_acquire()
                .map_err(|_| conflict("A Codex refresh is already running."))?,
        ),
        None => None,
    };
    let (cache, mut tx) = inspect(app, login, home).await?;
    // Reserve checks need only quota windows. Only an explicit refresh
    // supplies a snapshot and may update the catalog and opted-in presets.
    let receipt = if let Some(snapshot) = enrollment
        && cache["signed_in"] != false
    {
        families::apply(&mut tx, login, snapshot, &cache["models"]).await?
    } else {
        Value::Null
    };
    tx.commit().await?;
    Ok((receipt, cache))
}

/// Read this login's Codex windows again. It costs no usage; a failed read
/// leaves the stored ones.
pub(crate) async fn read_again(app: &App, login: &str) {
    if let Ok(home) = crate::connections::profile(app, login).await {
        let _ = refresh(app, login, home.as_deref(), None).await;
    }
}

/// One bounded Codex probe under the harness permit. Quota windows are
/// stored in the returned transaction. It waits for a probe that is running.
pub(super) async fn inspect<'a>(
    app: &'a App,
    login: &str,
    home: Option<&Path>,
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
    let _permit = tokio::time::timeout(std::time::Duration::from_secs(12), PROBES.acquire())
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| conflict("A Codex refresh is already running."))?;
    let cache=probe::inspect(&app.cfg.codex,home).await.map_err(|_|bad(
        "Couldn’t read Codex. Check your CLI login on this server. Previous readings are unchanged."))?;
    let mut tx = app.db.begin().await?;
    if cache["signed_in"] != false {
        store(&mut tx, login, "codex", &cache["windows"]).await?;
    }
    Ok((cache, tx))
}

/// Seconds a reading below the reserve counts as current.
const RECENT: i64 = 300;

#[derive(sqlx::FromRow)]
pub(super) struct Reading {
    bucket: String,
    used: f64,
    /// Seconds since it was read.
    age: i64,
    /// When its window starts over, if the provider said so.
    reset: Option<i64>,
}

impl Reading {
    fn recent(&self) -> bool {
        self.age <= RECENT
    }

    fn applies(&self, lead: &Lead) -> bool {
        let model = lead
            .model
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match (lead.provider.as_str(), self.bucket.as_str()) {
            ("codex", "codex") => true,
            ("codex", bucket) => model.eq_ignore_ascii_case(bucket),
            // A weekly window of one family, as `seven_day_opus`.
            ("claude", bucket) => bucket
                .strip_prefix("seven_day_")
                .filter(|name| FAMILIES.contains(name))
                .is_none_or(|family| model.is_empty() || model.contains(family)),
            _ => false,
        }
    }
}

/// A lead at the reserve: the most used window, and when the last of those
/// that hold it starts over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Full {
    pub used: f64,
    pub until: Option<i64>,
}

/// `at` is the owner's reserve: the percent of a window that holds new work.
/// A known reserve lasts to the end of its window.
pub(super) fn full(lead: &Lead, readings: &[Reading], at: f64) -> Option<Full> {
    readings
        .iter()
        .filter(|w| w.applies(lead) && w.used >= at && (w.reset.is_some() || w.recent()))
        .map(|w| Full {
            used: w.used,
            until: w.reset,
        })
        .reduce(|a, b| Full {
            used: a.used.max(b.used),
            until: a.until.zip(b.until).map(|(a, b)| a.max(b)),
        })
}

/// Whether any window of this provider was read in the last `seconds`.
pub(super) async fn read_within(
    app: &App,
    login: &str,
    provider: &str,
    seconds: f64,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM rate_windows WHERE login=$1 AND provider=$2
             AND checked_at>now()-make_interval(secs=>$3))",
    )
    .bind(login)
    .bind(provider)
    .bind(seconds)
    .fetch_one(&app.db)
    .await
}

/// Seconds until no reading of `lead` is current any more.
pub(super) fn current_for(lead: &Lead, readings: &[Reading]) -> Option<i64> {
    readings
        .iter()
        .filter(|w| w.applies(lead) && w.recent())
        .map(|w| RECENT - w.age)
        .max()
}

#[derive(Debug, PartialEq)]
enum Capacity {
    Reserved,
    Below,
    Unknown,
}

fn capacity(lead: &Lead, readings: &[Reading], at: f64) -> Capacity {
    if full(lead, readings, at).is_some() {
        return Capacity::Reserved;
    }
    // Do not spend on a stale low reading, or infer any headroom from a
    // missing window.
    if readings
        .iter()
        .any(|w| w.applies(lead) && w.recent() && w.used < at)
    {
        return Capacity::Below;
    }
    Capacity::Unknown
}

async fn check(app: &App, login: &str, home: Option<&Path>, lead: &Lead) -> sqlx::Result<Capacity> {
    // Someone just opened a chat: use the reading that is under way.
    let joined = fresh::joined(login, &lead.provider).await;
    if lead.provider == "codex" && !joined {
        // A failed probe never erases a known active reserve.
        let _ = refresh(app, login, home, None).await;
    }
    stored(app, login, lead).await
}

async fn stored(app: &App, login: &str, lead: &Lead) -> sqlx::Result<Capacity> {
    let readings = readings(app, login, &lead.provider).await?;
    let at = percent(app).await?;
    Ok(capacity(lead, &readings, f64::from(at)))
}

/// The stored readings of every window that has not started over since.
pub(super) async fn readings(app: &App, login: &str, provider: &str) -> sqlx::Result<Vec<Reading>> {
    sqlx::query_as(
        "SELECT bucket,used,ceil(extract(epoch FROM now()-checked_at))::bigint AS age,
                reset_at AS reset FROM rate_windows
         WHERE login=$1 AND provider=$2 AND (reset_at IS NULL OR reset_at>extract(epoch FROM now()))",
    )
    .bind(login)
    .bind(provider)
    .fetch_all(&app.db)
    .await
}

pub(super) async fn percent(app: &App) -> sqlx::Result<i32> {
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

/// Where a walk down a policy gets its answers.
pub(super) enum Look<'a> {
    /// A turn starts: check the sign-in and read usage again.
    Start(Option<&'a Path>),
    /// Someone looks at a screen: only what the host already knows.
    Known(&'a Known),
}

impl Look<'_> {
    async fn ready(&self, app: &App, login: &str, lead: &Lead, standard: bool) -> bool {
        use super::defaults::{reachable, usable};
        match self {
            // A saved preset may name a model its CLI does not list.
            Self::Start(home) if standard => usable(app, login, *home, lead).await,
            Self::Start(home) => reachable(app, login, *home, lead).await,
            Self::Known(known) => known.ready(app, login, lead, standard).await,
        }
    }

    async fn capacity(&self, app: &App, login: &str, lead: &Lead) -> sqlx::Result<Capacity> {
        match self {
            Self::Start(home) => check(app, login, *home, lead).await,
            Self::Known(known) => Ok(match capacity(lead, known.readings(lead), known.at()) {
                // The turn itself reads Codex first, which costs no usage.
                Capacity::Unknown if lead.provider == "codex" => Capacity::Below,
                capacity => capacity,
            }),
        }
    }
}

/// Why a walk passes a lead over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Why {
    Unready,
    Full,
    Unread,
}

/// The first lead of a policy that can run now, and those before it.
#[derive(Default)]
pub(super) struct Walk {
    pub chosen: Option<Lead>,
    pub passed: Vec<(Lead, Why)>,
    vault: Option<Lead>,
    /// The first choice of a saved preset, kept without a usage reading.
    kept: bool,
}

/// The one place that decides which lead runs. One that is signed out or at
/// the reserve gives way to the next.
pub(super) async fn walk(
    app: &App,
    login: &str,
    Policy { primary, fallback }: &Policy,
    look: Look<'_>,
) -> sqlx::Result<Walk> {
    let mut walk = Walk::default();
    for (n, lead) in std::iter::once(primary).chain(fallback.leads()).enumerate() {
        let why = if matches!(look, Look::Start(_))
            && super::defaults::vault_waits(app, login, lead).await
        {
            if look.capacity(app, login, lead).await? != Capacity::Reserved {
                walk.vault.get_or_insert_with(|| lead.clone());
            }
            Why::Unready
        } else if !look.ready(app, login, lead, fallback.standard).await {
            Why::Unready
        } else {
            match look.capacity(app, login, lead).await? {
                Capacity::Reserved => Why::Full,
                Capacity::Unknown if n > 0 && !unread(lead, fallback) => Why::Unread,
                capacity => {
                    walk.kept = capacity == Capacity::Unknown
                        && n == 0
                        && !fallback.standard
                        && lead.provider != "opencode";
                    walk.chosen = Some(lead.clone());
                    return Ok(walk);
                }
            }
        };
        walk.passed.push((lead.clone(), why));
    }
    Ok(walk)
}

/// Where work without a chat of its own stands with its models.
pub(crate) enum Free {
    Lead(Lead),
    /// All are at their limit or the reserve: when one is back, if known.
    At(Option<i64>),
    /// None is connected, and how to change that.
    None(String),
}

/// The first lead of `policy` that can run now.
pub(crate) async fn free(
    app: &App,
    login: &str,
    home: Option<&Path>,
    policy: &Policy,
) -> sqlx::Result<Free> {
    let walk = walk(app, login, policy, Look::Start(home)).await?;
    if let Some(lead) = walk.chosen {
        return Ok(Free::Lead(lead));
    }
    let at = percent(app).await?;
    let mut back = Vec::new();
    for (lead, _) in walk.passed.iter().filter(|(_, why)| *why == Why::Full) {
        let readings = readings(app, login, &lead.provider).await?;
        back.push(full(lead, &readings, f64::from(at)).and_then(|f| f.until));
    }
    Ok(if back.is_empty() {
        Free::None(stopped(&walk, policy.fallback.standard, at))
    } else {
        Free::At(back.into_iter().flatten().min())
    })
}

/// What a turn says when no lead of its policy can run now.
pub(super) fn stopped(walk: &Walk, standard: bool, at: i32) -> String {
    let met = |why| walk.passed.iter().any(|(_, w)| *w == why);
    if !met(Why::Full) {
        return if standard {
            super::defaults::CONNECT.into()
        } else {
            format!(
                "{} No fallback can run now. Check Settings → Connections or choose another model.",
                passed_over(walk, at).unwrap_or_default()
            )
        };
    }
    if met(Why::Unread) {
        return format!(
            "Primary usage reached {at}% and fallback usage is unknown. Go over, or choose another lead."
        );
    }
    format!(
        "Every {} is at {at}% usage or more, or not available. Go over, choose another model or wait for a reset.",
        if standard {
            "default model for this role"
        } else {
            "model of this preset"
        }
    )
}

/// Why the first choice does not run.
fn passed_over(walk: &Walk, at: i32) -> Option<String> {
    let (lead, why) = walk.passed.first()?;
    let name = super::defaults::name(lead);
    Some(match why {
        Why::Unready => format!("{name} is not available."),
        Why::Full => format!("{name} is at {at}% usage or more."),
        Why::Unread => format!("{name} has no current usage reading."),
    })
}

/// A message after Close tries the same model, even if the last
/// reading is still full. Another limit must ask, not silently switch.
async fn reopening(app: &App, run: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM runs r JOIN LATERAL (
            SELECT provider,model,limited FROM runs WHERE conversation_id=r.conversation_id AND live_drive IS NULL
              AND (created_at,id)<(r.created_at,r.id) ORDER BY created_at DESC,id DESC LIMIT 1
         ) prior ON prior.provider=r.provider AND prior.model IS NOT DISTINCT FROM r.model
         WHERE r.id=$1 AND r.delivery IS NULL AND prior.limited->>'choice'='close'
           AND (r.job_follow_up AND r.job_parent IS NULL AND r.release_news IS NULL OR r.setup_grant IS NOT NULL
                OR EXISTS(SELECT FROM ops_requests WHERE run_id=r.id AND started_by='owner'))
           AND r.role_message IS NULL AND NOT EXISTS(
                SELECT FROM question_answers WHERE run_id=r.id AND place='woke'))",
    )
    .bind(run)
    .fetch_one(&app.db)
    .await
}

/// The first lead of a preset, or of a role's default row, that can run now
/// and is below the reserve.
pub async fn choose(
    app: &App,
    login: &str,
    home: Option<&Path>,
    policy: Policy,
    run: Uuid,
) -> anyhow::Result<(Option<Lead>, String)> {
    let at = percent(app).await?;
    let standard = policy.fallback.standard;
    let walk = walk(app, login, &policy, Look::Start(home)).await?;
    if matches!(walk.passed.first(), Some((_, Why::Full))) && reopening(app, run).await? {
        return Ok((Some(policy.primary), String::new()));
    }
    if let Some(lead) = &walk.chosen {
        let reason = if walk.kept {
            "Primary usage unavailable. Kept the chosen lead.".into()
        } else {
            passed_over(&walk, at).map_or_else(String::new, |why| {
                let kind = if standard { "default" } else { "fallback" };
                format!(
                    "{why} Using {}, the next {kind}.",
                    super::defaults::name(lead)
                )
            })
        };
        return Ok((walk.chosen, reason));
    }
    if let Some((lead, _)) = walk.passed.iter().find(|(_, why)| *why == Why::Full) {
        if crate::limits::approved(app, run).await? {
            return Ok((Some(lead.clone()), over(at)));
        }
        if walk.vault.is_none() {
            crate::limits::held(app, run).await?;
        }
    }
    if let Some(lead) = walk.vault {
        return Err(crate::scheduler::VaultWait(lead).into());
    }
    Ok((None, stopped(&walk, standard, at)))
}

/// Whether a fallback may run without a usage reading: the person allowed
/// it, or its provider never reports one.
pub(super) fn unread(lead: &Lead, fallback: &super::Fallback) -> bool {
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
                "Primary usage unavailable. Kept the chosen subagent model.".into(),
            ));
        }
        Capacity::Reserved => {}
    }
    let mut reason = format!("The selected subagent reached {at}% usage.");
    let waived = fallback.as_ref().is_some_and(|f| f.allow_unknown);
    let leads: Vec<Lead> = fallback.iter().flat_map(|f| f.leads()).cloned().collect();
    for lead in leads {
        match helper_check(app, login, home, &lead).await? {
            Capacity::Reserved => {}
            Capacity::Unknown if !waived && lead.provider != "opencode" => {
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
        Capacity::Reserved => Some(format!("The selected subagent reached {at}% usage.")),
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
) -> anyhow::Result<Option<Lead>> {
    let (choice, reason) = choose(app, login, home, policy, run).await?;
    if let Some(lead) = &choice {
        sqlx::query("UPDATE runs SET provider=$2,model=$3,effort=$4,route_reason=nullif($5,'')
             WHERE id=$1 AND NOT cancel_requested AND ($5<>'' OR (provider,model,effort) IS DISTINCT FROM ($2,$3,$4))")
            .bind(run).bind(&lead.provider).bind(&lead.model).bind(&lead.effort).bind(&reason).execute(&app.db).await?;
    } else {
        sqlx::query("UPDATE runs SET route_reason=$2,progress=CASE WHEN cancel_requested THEN 'Cancelled' ELSE $2 END,
             status=CASE WHEN cancel_requested THEN 'cancelled' ELSE 'blocked' END,finished_at=now()
             WHERE id=$1 AND status='running'").bind(run).bind(&reason).execute(&app.db).await?;
    }
    if !reason.is_empty() {
        app.private_changed_in(login, What::of(run).on(About::Queue));
    }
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
        let row = |bucket: &str, used, recent, known_reset: bool| Reading {
            bucket: bucket.into(),
            used,
            age: if recent { 0 } else { RECENT + 1 },
            reset: known_reset.then_some(1_900_000_000),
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
    fn a_full_lead_is_free_when_its_last_full_window_starts_over() {
        let opus = Lead {
            provider: "claude".into(),
            model: Some("opus".into()),
            effort: None,
        };
        let row = |bucket: &str, used, age, reset| Reading {
            bucket: bucket.into(),
            used,
            age,
            reset,
        };
        let hours = row("five_hour", 100., 0, Some(500));
        let week = row("seven_day_opus", 93., 999, Some(900));
        let other = row("seven_day_sonnet", 100., 0, Some(5000));
        let low = row("seven_day", 20., 60, Some(7000));
        let found = full(&opus, &[hours, week, other, low], 90.).unwrap();
        assert_eq!((found.used, found.until), (100., Some(900)));
        // Without a stated reset it holds only while the reading is current.
        let open = row("five_hour", 95., 10, None);
        assert_eq!(full(&opus, &[open], 90.).unwrap().until, None);
        assert!(full(&opus, &[row("five_hour", 95., 301, None)], 90.).is_none());
        let readings = [
            row("five_hour", 10., 100, None),
            row("seven_day", 10., 400, None),
        ];
        assert_eq!(current_for(&opus, &readings), Some(200));
    }

    // The shape @anthropic-ai/claude-agent-sdk 0.3.357 declares for Claude Code 2.1.357.
    #[test]
    fn a_usage_answer_gives_the_plan_and_single_model_windows() {
        let at = "2026-12-24T14:00:00.000Z";
        let reply = json!({"session":{"model_usage":{}},"subscription_type":"max","rate_limits_available":true,
            "rate_limits":{"five_hour":{"utilization":100,"utilization_precise":99.9,"resets_at":at},
                "seven_day":{"utilization":41,"resets_at":null},"seven_day_opus":null,
                "seven_day_oauth_apps":{"utilization":5,"resets_at":at},
                "seven_day_sonnet":{"utilization":null,"resets_at":at},
                "model_scoped":[{"display_name":"Fable","utilization":96,"resets_at":at},
                    {"display_name":"Something new","utilization":99,"resets_at":at}],
                "extra_usage":{"is_enabled":false,"utilization":null}}});
        assert_eq!(
            Value::Array(claude_usage(&reply)),
            json!([{"bucket":"five_hour","minutes":300,"used":100.0,"reset":1798120800},
                {"bucket":"seven_day","minutes":10080,"used":41.0,"reset":null},
                {"bucket":"seven_day_fable","minutes":10080,"used":96.0,"reset":1798120800}])
        );
        // Signed in with an API key: no plan, so no windows.
        let none = json!({"rate_limits_available":false,"rate_limits":null});
        assert!(claude_usage(&none).is_empty());
        let week = [Reading {
            bucket: "seven_day_fable".into(),
            used: 96.,
            age: 0,
            reset: Some(1_798_120_800),
        }];
        let lead = |model: &str| Lead {
            provider: "claude".into(),
            model: Some(model.into()),
            effort: None,
        };
        assert!(full(&lead("fable"), &week, 90.).is_some());
        assert!(full(&lead("opus"), &week, 90.).is_none());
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
            age: 0,
            reset: Some(1_900_000_000),
        }];
        assert_eq!(capacity(&lead, &used, 90.), Capacity::Reserved);
        assert_eq!(capacity(&lead, &used, 95.), Capacity::Below);
        assert_eq!(capacity(&lead, &used, 50.), Capacity::Reserved);
    }
}
