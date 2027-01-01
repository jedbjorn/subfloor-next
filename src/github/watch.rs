//! The PR watcher. Each open pull request the host opened, and each from
//! Dependabot that REV approved as it is, is read by number,
//! with the check runs and statuses of its current head, on a schedule kept
//! on its own row. Never a list call. GitHub failures back off per pull
//! request and are logged once per change of class; they never touch the
//! run that owns the pull request. Signed deliveries only move the next read
//! forward. Other modules learn of a change through `subscribe` or `since`.
use super::{
    broker::{Answer, Failure, Read, Repository, sha},
    checks::{self, Key, Policy, Source, Verdict},
};
use crate::{
    Api, App,
    auth::Operator,
    changes::{About, What},
    loops::{On, backoff, run_loop},
    missing,
};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

// Seconds, before the scratch-server time scale.
/// The first read after a push or a head GitHub moved.
const FIRST: f64 = 120.0;
/// Then every 3 minutes for the first 20 minutes,
const EARLY: (f64, f64) = (180.0, 1200.0);
/// every 5 minutes up to 2 hours, while CI runs,
const STEADY: (f64, f64) = (300.0, 7200.0);
/// and every 15 minutes after that.
const SLOW: f64 = 900.0;
/// No checks this long after the head was seen, with CI Off or Advisory: no CI.
/// A check that shows up later still counts: see [`confirm`] for a merge.
const NO_CI_AFTER: f64 = 180.0;
/// Server errors and timeouts: 5 minutes, doubling, at most an hour.
const BACKOFF: (f64, f64) = (300.0, 3600.0);
/// GitHub unreachable this long becomes an attention item for the project.
const NOTICE_AFTER: f64 = 1800.0;
/// Hints and "Check now" never read one pull request more often than this.
const MIN_GAP: f64 = 10.0;
/// The longest the loop sleeps without looking at the table.
const TICK: f64 = 30.0;

/// `SF_PR_WATCH_SCALE` (0 < s ≤ 1) shortens every interval above, on a
/// scratch server only, so tests see minutes as fractions of a second.
/// GitHub's own rate-limit reset is never scaled.
static SCALE: LazyLock<f64> = LazyLock::new(|| {
    let scratch = std::env::var_os("SF_SCRATCH_SERVER").is_some_and(|v| v == "1");
    std::env::var("SF_PR_WATCH_SCALE")
        .ok()
        .filter(|_| scratch)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0 && *s <= 1.0)
        .unwrap_or(1.0)
});

pub(crate) fn secs(base: f64) -> f64 {
    base * *SCALE
}

static WAKE: Notify = Notify::const_new();
/// One read of a pull request at a time, whoever asks.
static READING: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Mutex::default);

fn slot(id: Uuid) -> Arc<tokio::sync::Mutex<()>> {
    READING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(id)
        .or_default()
        .clone()
}

/// One recorded change on a pull request: its checks, open/closed/merged,
/// draft/ready, the head GitHub reports, or GitHub's mergeable state.
#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
pub(crate) struct Transition {
    pub id: i64,
    pub pull_request: Uuid,
    pub run_id: Uuid,
    pub kind: String,
    pub value: String,
    pub head_sha: String,
    #[sqlx(json)]
    pub failing: Vec<String>,
    pub at_ms: i64,
}

/// What changed for this pull request after transition `after`, oldest first.
pub(crate) async fn since(
    db: &PgPool,
    pull_request: Uuid,
    after: i64,
) -> sqlx::Result<Vec<Transition>> {
    sqlx::query_as(
        "SELECT t.id,t.pull_request,p.run_id,t.kind,t.value,t.head_sha,t.failing,run_ms(t.at) AS at_ms
         FROM pr_transitions t JOIN pull_requests p ON p.id=t.pull_request
         WHERE t.pull_request=$1 AND t.id>$2 ORDER BY t.id LIMIT 500",
    )
    .bind(pull_request)
    .bind(after)
    .fetch_all(db)
    .await
}

/// The host pushed a repair round to this pull request's branch: nothing is
/// approved at the new head yet, and it is read on the after-push schedule.
pub(crate) async fn pushed(
    db: &PgPool,
    pull_request: Uuid,
    head: &str,
    tree: &str,
    base: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE pull_requests SET head_sha=$2,pushed_tree=$4,base_sha=$5,approved_tree=NULL,
            observed_head=$2,head_seen_at=now(),updated_at=now(),
            next_poll_at=CASE WHEN state='open' AND failure_class IS DISTINCT FROM 'access_lost'
                THEN now()+$3*interval '1 second' ELSE next_poll_at END
         WHERE id=$1",
    )
    .bind(pull_request)
    .bind(head)
    .bind(secs(FIRST))
    .bind(tree)
    .bind(base)
    .execute(db)
    .await?;
    WAKE.notify_one();
    Ok(())
}

/// Watch a pull request the host didn't open: Dependabot's, that `run`
/// verified as it is. One row each, for the work that verified it last.
pub(super) async fn theirs(
    db: &mut PgConnection,
    run: Uuid,
    source: &super::bot_pr::Source,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO pull_requests(project_id,run_id,repository,number,base_sha,head_sha,
            pushed_tree,approved_tree,draft,opened_by)
         SELECT c.project_id,r.id,$2,$3,$4,$5,$6,$6,false,c.owner_login
         FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$1
         ON CONFLICT (project_id,lower(repository),number) WHERE branch IS NULL DO UPDATE
         SET run_id=excluded.run_id,base_sha=excluded.base_sha,head_sha=excluded.head_sha,
            pushed_tree=excluded.pushed_tree,approved_tree=excluded.approved_tree,state='open',
            opened_by=excluded.opened_by,head_seen_at=NULL,updated_at=now()",
    )
    .bind(run)
    .bind(&source.repository)
    .bind(source.number)
    .bind(&source.base)
    .bind(&source.head)
    .bind(&source.tree)
    .execute(db)
    .await?;
    Ok(())
}

/// The project's GitHub connection may have changed: look at parked rows now.
pub(crate) fn wake() {
    WAKE.notify_one();
}

pub(crate) async fn worker(app: App, stop: watch::Receiver<bool>) {
    run_loop(
        &app,
        stop,
        On {
            name: "GitHub watch",
            hears: &[],
            wake: Some(&WAKE),
        },
        (),
        |app, stop, ()| Box::pin(async move { Ok(due_in(tick(app, stop).await?, TICK)) }),
    )
    .await;
}

/// The wait until what is due in so many seconds, at most `longest`.
pub(super) fn due_in(seconds: f64, longest: f64) -> Duration {
    Duration::from_secs_f64(seconds.clamp(0.02, secs(longest).max(0.02)))
}

/// Adopt new rows, unpark rows whose GitHub connection changed, read what is
/// due. Returns seconds until the next due read.
async fn tick(app: &App, stop: &watch::Receiver<bool>) -> sqlx::Result<f64> {
    sqlx::query(
        "UPDATE pull_requests SET head_seen_at=created_at,observed_head=head_sha,
            next_poll_at=created_at+$1*interval '1 second'
         WHERE head_seen_at IS NULL AND state='open'",
    )
    .bind(secs(FIRST))
    .execute(&app.db)
    .await?;
    sqlx::query(
        "UPDATE pull_requests p SET next_poll_at=now(),parked_revision=NULL
         FROM github_projects g WHERE g.project_id=p.project_id AND p.state='open'
           AND p.failure_class='access_lost' AND p.parked_revision IS NOT NULL
           AND g.revision<>p.parked_revision",
    )
    .execute(&app.db)
    .await?;
    let waiting = super::credential::waiting(&app.db).await?;
    let due: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM pull_requests WHERE next_poll_at<=now() AND project_id<>ALL($1)
         ORDER BY next_poll_at LIMIT 16",
    )
    .bind(&waiting)
    .fetch_all(&app.db)
    .await?;
    for id in due {
        if *stop.borrow() {
            break;
        }
        // A read the API holds finishes there; this loop never waits on it.
        let slot = slot(id);
        let Ok(_guard) = slot.try_lock() else {
            continue;
        };
        poll(app, id).await;
    }
    let next: Option<f64> = sqlx::query_scalar(
        "SELECT extract(epoch FROM min(next_poll_at)-now())::float8 FROM pull_requests
         WHERE next_poll_at IS NOT NULL AND project_id<>ALL($1)",
    )
    .bind(&waiting)
    .fetch_one(&app.db)
    .await?;
    Ok(next.unwrap_or(f64::MAX))
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    project_id: Uuid,
    repository: String,
    number: i32,
    /// None for one the host didn't open.
    branch: Option<String>,
    head: String,
    head_age: f64,
    opened_by: String,
    due: bool,
    revision: Option<i64>,
    bound: Option<String>,
    ci: String,
    #[sqlx(json)]
    required: Vec<Key>,
}

async fn load(db: &PgPool, id: Uuid) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(
        "SELECT p.id,p.project_id,p.repository,p.number,p.branch,
            coalesce(p.observed_head,p.head_sha) AS head,
            extract(epoch FROM now()-coalesce(p.head_seen_at,p.created_at))::float8 AS head_age,
            p.opened_by,coalesce(p.next_poll_at<=now(),false) AS due,
            g.revision,g.repository AS bound,coalesce(g.ci,'off') AS ci,
            coalesce(g.required,'[]') AS required
         FROM pull_requests p LEFT JOIN github_projects g ON g.project_id=p.project_id
         WHERE p.id=$1",
    )
    .bind(id)
    .fetch_optional(db)
    .await
}

/// Read one due pull request and record the outcome. The caller holds its slot.
async fn poll(app: &App, id: Uuid) {
    let outcome = async {
        let Some(row) = load(&app.db, id).await? else {
            return Ok(());
        };
        if !row.due
            || super::credential::waiting(&app.db)
                .await?
                .contains(&row.project_id)
        {
            return Ok(());
        }
        let revision = row.revision.unwrap_or(0);
        let bound = row
            .bound
            .as_deref()
            .filter(|b| b.eq_ignore_ascii_case(&row.repository));
        let result = match bound {
            None => Err(Failure::AccessLost),
            Some(name) => {
                let repo = Repository {
                    db: &app.db,
                    project: row.project_id,
                    revision,
                    name,
                };
                read(&repo, &row).await
            }
        };
        match result {
            Ok(reading) => record(app, &row, reading).await,
            Err(failure) => failed(app, &row, failure, revision).await,
        }
    };
    if let Err(e) = outcome.await {
        eprintln!("GitHub watch: could not record a reading: {e}");
    }
}

/// Read a pull request now, whatever its schedule, before the host acts on
/// "no checks". Returns the checks recorded for `head`, None when the read
/// failed or the head moved.
pub(crate) async fn confirm(app: &App, id: Uuid, head: &str) -> sqlx::Result<Option<String>> {
    let slot = slot(id);
    let _reading = slot.lock().await;
    let asked: Option<f64> = sqlx::query_scalar(
        "UPDATE pull_requests SET next_poll_at=now() WHERE id=$1 AND state='open'
         RETURNING extract(epoch FROM clock_timestamp())::float8",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let Some(asked) = asked else { return Ok(None) };
    poll(app, id).await;
    sqlx::query_scalar(
        "SELECT ci_state FROM pull_requests WHERE id=$1 AND ci_head=$2 AND failure_class IS NULL
            AND last_read_at>=to_timestamp($3)",
    )
    .bind(id)
    .bind(head)
    .bind(asked - 1.0)
    .fetch_optional(&app.db)
    .await
}

/// What one read of a pull request found.
struct Reading {
    state: &'static str,
    draft: bool,
    head: String,
    mergeable: Option<&'static str>,
    /// Only for an open pull request; a closed one keeps its last checks.
    checks: Option<Verdict>,
    /// The checks behind it, for choosing required CI.
    seen: Vec<Key>,
    /// The commit a merged one became.
    merge_sha: Option<String>,
    /// Checks reported none yet and CI is not Required: read again when the
    /// no-CI window closes.
    settling: bool,
}

const MERGEABLE: [&str; 7] = [
    "clean",
    "dirty",
    "blocked",
    "behind",
    "unstable",
    "has_hooks",
    "draft",
];

/// The facts the watcher keeps from a pull request, if it is the one on
/// record: same number, repository and, where the host opened it, `sf/`
/// branch, a plain head.
fn facts(
    pr: &Value,
    repository: &str,
    number: i32,
    branch: Option<&str>,
) -> Option<(&'static str, bool, String, Option<&'static str>)> {
    let same = |v: &Value| {
        v.as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(repository))
    };
    let head = pr["head"]["sha"].as_str()?;
    let plain = head.len() == 40 && head.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    if pr["number"].as_i64() != Some(number.into())
        || branch.is_some_and(|b| pr["head"]["ref"] != b)
        || !same(&pr["base"]["repo"]["full_name"])
        || !same(&pr["head"]["repo"]["full_name"])
        || !plain
    {
        return None;
    }
    let merged = pr["merged"] == true || pr["merged_at"].is_string();
    let state = match pr["state"].as_str()? {
        "open" => "open",
        "closed" if merged => "merged",
        "closed" => "closed",
        _ => return None,
    };
    let mergeable = pr["mergeable_state"]
        .as_str()
        .and_then(|m| MERGEABLE.iter().find(|&&k| k == m).copied());
    Some((state, pr["draft"] == true, head.to_owned(), mergeable))
}

async fn read(repo: &Repository<'_>, row: &Row) -> Result<Reading, Failure> {
    let pull = repo.watched(Read::Pull(row.number)).await?.value;
    let (state, draft, head, mergeable) =
        facts(&pull, repo.name, row.number, row.branch.as_deref()).ok_or(Failure::Unreachable)?;
    let mut reading = Reading {
        state,
        draft,
        head,
        mergeable,
        checks: None,
        seen: vec![],
        merge_sha: sha(&pull["merge_commit_sha"])
            .ok()
            .filter(|_| state == "merged")
            .map(str::to_owned),
        settling: false,
    };
    if state != "open" {
        return Ok(reading);
    }
    let policy = Policy {
        ci: row.ci.clone(),
        required: row.required.clone(),
    };
    let head = reading.head.as_str();
    let mut seen = Vec::new();
    let mut partial = false;
    if policy.reads(Source::Check) {
        let Answer { value, .. } = repo.watched(Read::Checks(head)).await?;
        let listed = value["check_runs"].as_array().map_or(0, Vec::len) as u64;
        partial |= value["total_count"].as_u64() != Some(listed);
        seen.extend(checks::seen_runs(repo.name, head, &value).map_err(|_| Failure::Unreachable)?);
    }
    if policy.reads(Source::Status) {
        let Answer { value, .. } = repo.watched(Read::Statuses(head)).await?;
        seen.extend(
            checks::seen_statuses(repo.name, head, &value).map_err(|_| Failure::Unreachable)?,
        );
    }
    let age = if head == row.head { row.head_age } else { 0.0 };
    let settled = age >= secs(NO_CI_AFTER);
    reading.seen = checks::keys(&seen);
    let verdict = checks::verdict(&policy, seen, partial, settled);
    reading.settling = verdict.total == 0 && verdict.state == "pending" && !settled;
    reading.checks = Some(verdict);
    Ok(reading)
}

/// Seconds until the next read of an open pull request whose head is `age`
/// seconds old (scaled).
fn cadence(age: f64, moved: bool, settling: bool) -> f64 {
    let base = if moved || age < secs(FIRST) {
        secs(FIRST) - if moved { 0.0 } else { age }
    } else if age < secs(EARLY.1) {
        secs(EARLY.0)
    } else if age < secs(STEADY.1) {
        secs(STEADY.0)
    } else {
        secs(SLOW)
    };
    let base = base.max(secs(1.0));
    if settling {
        // Settle "no CI" soon after its window closes.
        base.min((secs(NO_CI_AFTER) - age).max(0.0) + secs(1.0))
    } else {
        base
    }
}

#[derive(sqlx::FromRow)]
struct Current {
    state: String,
    draft: bool,
    head: String,
    ci_state: String,
    ci_head: Option<String>,
    mergeable_state: Option<String>,
    failure_class: Option<String>,
    head_age: f64,
}

async fn current(db: &mut PgConnection, id: Uuid) -> sqlx::Result<Current> {
    sqlx::query_as(
        "SELECT state,draft,coalesce(observed_head,head_sha) AS head,ci_state,ci_head,
            mergeable_state,failure_class,
            extract(epoch FROM now()-coalesce(head_seen_at,created_at))::float8 AS head_age
         FROM pull_requests WHERE id=$1 FOR UPDATE",
    )
    .bind(id)
    .fetch_one(db)
    .await
}

/// The changes one reading makes, in a fixed order: head, state, draft,
/// mergeable state, checks. Equal values write nothing.
fn changes(now: &Current, reading: &Reading) -> Vec<(&'static str, String, Vec<String>)> {
    let mut out = Vec::new();
    let moved = reading.head != now.head;
    if moved {
        out.push(("head", reading.head.clone(), vec![]));
    }
    if reading.state != now.state {
        out.push(("state", reading.state.to_owned(), vec![]));
    }
    if reading.draft != now.draft {
        let value = if reading.draft { "draft" } else { "ready" };
        out.push(("draft", value.to_owned(), vec![]));
    }
    if let Some(m) = reading.mergeable
        && now.mergeable_state.as_deref() != Some(m)
    {
        out.push(("mergeable", m.to_owned(), vec![]));
    }
    if let Some(v) = &reading.checks
        && (v.state != now.ci_state || now.ci_head.as_deref() != Some(reading.head.as_str()))
    {
        out.push(("checks", v.state.to_owned(), v.failing.clone()));
    }
    out
}

async fn record(app: &App, row: &Row, reading: Reading) -> sqlx::Result<()> {
    let mut tx = app.db.begin().await?;
    let now = current(&mut tx, row.id).await?;
    let moved = reading.head != now.head;
    let open = reading.state == "open";
    let next = open.then(|| {
        cadence(
            if moved { 0.0 } else { now.head_age },
            moved,
            reading.settling,
        )
    });
    let news = changes(&now, &reading);
    let told = !news.is_empty();
    for (kind, value, failing) in news {
        sqlx::query(
            "INSERT INTO pr_transitions(pull_request,kind,value,head_sha,failing)
             VALUES ($1,$2,$3,$4,$5)",
        )
        .bind(row.id)
        .bind(kind)
        .bind(value)
        .bind(&reading.head)
        .bind(json!(failing))
        .execute(&mut *tx)
        .await?;
    }
    // Merged on GitHub, or by the host just now. Only the change counts, so a
    // pull request recorded as merged earlier is never followed again.
    let merged = reading.state == "merged" && now.state != "merged";
    if merged {
        let sha = reading.merge_sha.as_deref().unwrap_or(&reading.head);
        super::merge::settle(&mut tx, row.id, None, &reading.head, sha, false).await?;
    }
    let verdict = reading.checks.as_ref();
    let red = verdict.filter(|v| v.state == "red");
    if let Some(v) = red {
        // News for the work itself: DEV repairs it (`delivery::ci`).
        sqlx::query(
            "UPDATE draft_pulls d SET next_at=now(),turn=d.turn+1 FROM pull_requests p
             WHERE p.id=$1 AND d.run_id=p.run_id
               AND (p.ci_state<>'red' OR p.ci_head IS DISTINCT FROM $2 OR p.ci_checks->'failing'<>$3)",
        )
        .bind(row.id)
        .bind(&reading.head)
        .bind(json!(v.failing))
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE pull_requests SET state=$2,draft=$3,observed_head=$4,
            head_seen_at=CASE WHEN $5 THEN now() ELSE coalesce(head_seen_at,created_at) END,
            mergeable_state=coalesce($6,mergeable_state),
            ci_state=coalesce($7,ci_state),ci_head=CASE WHEN $7 IS NULL THEN ci_head ELSE $4 END,
            ci_checks=coalesce($8,ci_checks),
            -- A source not read or silent so far keeps what it had.
            ci_seen=$10||coalesce((SELECT jsonb_agg(k) FROM jsonb_array_elements(ci_seen) k
                WHERE NOT EXISTS(SELECT FROM jsonb_array_elements($10) n WHERE n->'source'=k->'source')),'[]'),
            failure_class=NULL,failure_since=NULL,failures=0,parked_revision=NULL,
            last_ok_at=now(),last_read_at=now(),
            next_poll_at=now()+$9*interval '1 second',updated_at=now(),
            -- Whatever changed, its merge is looked at again.
            merge_next_at=CASE WHEN $11 THEN now() ELSE merge_next_at END
         WHERE id=$1",
    )
    .bind(row.id)
    .bind(reading.state)
    .bind(reading.draft)
    .bind(&reading.head)
    .bind(moved)
    .bind(reading.mergeable)
    .bind(verdict.map(|v| v.state))
    .bind(verdict.map(|v| json!({"total": v.total, "done": v.done, "failing": v.failing})))
    .bind(next)
    .bind(json!(reading.seen))
    .bind(told)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if red.is_some() {
        super::draft::wake();
    }
    if told || merged {
        super::merge::wake();
        crate::conductor::parallel::wake();
    }
    if now.failure_class.is_some() {
        eprintln!(
            "GitHub watch: {}#{} reads again",
            row.repository, row.number
        );
    }
    let what = What::project(row.project_id).on(About::Github);
    if open {
        app.private_changed_in(&row.opened_by, what);
    } else {
        // It waits for the project's admins no more.
        app.changed_in(what);
    }
    Ok(())
}

fn class(failure: Failure) -> &'static str {
    match failure {
        Failure::Unreachable => "unreachable",
        Failure::RateLimited(_) => "rate_limited",
        Failure::AccessLost => "access_lost",
    }
}

/// Seconds until the next read after `failures` failures in a row of one
/// class, or None to park. `now` is Unix seconds; GitHub's reset is not scaled.
fn retry(failure: Failure, failures: i32, now: i64) -> Option<f64> {
    match failure {
        Failure::Unreachable | Failure::RateLimited(None) => {
            backoff(failures, BACKOFF.0, BACKOFF.1, None).map(secs)
        }
        Failure::RateLimited(Some(reset)) => Some((reset - now).clamp(1, 3600) as f64),
        Failure::AccessLost => None,
    }
}

async fn failed(app: &App, row: &Row, failure: Failure, revision: i64) -> sqlx::Result<()> {
    let class = class(failure);
    let mut tx = app.db.begin().await?;
    let (previous, count): (Option<String>, i32) =
        sqlx::query_as("SELECT failure_class,failures FROM pull_requests WHERE id=$1 FOR UPDATE")
            .bind(row.id)
            .fetch_one(&mut *tx)
            .await?;
    let same = previous.as_deref() == Some(class);
    let failures = if same { count.saturating_add(1) } else { 1 };
    let now = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| d.as_secs() as i64);
    let next = retry(failure, failures, now);
    sqlx::query(
        "UPDATE pull_requests SET failure_class=$2,
            failure_since=CASE WHEN failure_class IS NOT DISTINCT FROM $2 THEN failure_since ELSE now() END,
            failures=$3,parked_revision=CASE WHEN $2='access_lost' THEN $4 END,
            last_read_at=now(),next_poll_at=now()+$5*interval '1 second'
         WHERE id=$1",
    )
    .bind(row.id)
    .bind(class)
    .bind(failures)
    .bind(revision)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if !same {
        let what = match failure {
            Failure::Unreachable => "unreachable; retrying with backoff".to_owned(),
            Failure::RateLimited(_) => format!(
                "rate limited; next read in {}s",
                next.unwrap_or_default().round()
            ),
            Failure::AccessLost => {
                "access lost; stopped until the GitHub connection changes or Check now".to_owned()
            }
        };
        eprintln!("GitHub watch: {}#{} {what}", row.repository, row.number);
    }
    app.private_changed_in(
        &row.opened_by,
        What::project(row.project_id).on(About::Github),
    );
    Ok(())
}

/// A signed delivery about a check, status or pull request: read matching
/// watched pull requests now (within the minimum gap). Never sets state,
/// never ends a rate-limit wait and never unparks. Returns how many match.
pub(crate) async fn hint(
    db: &mut PgConnection,
    repository: &str,
    numbers: &[i32],
    heads: &[String],
) -> sqlx::Result<u64> {
    Ok(sqlx::query(
        "UPDATE pull_requests SET next_poll_at=greatest(now(),
            coalesce(last_read_at,'-infinity'::timestamptz)+$4*interval '1 second')
         WHERE lower(repository)=lower($1) AND state<>'merged'
           AND (next_poll_at IS NOT NULL OR state='closed')
           AND failure_class IS DISTINCT FROM 'rate_limited'
           AND failure_class IS DISTINCT FROM 'access_lost'
           AND (number=ANY($2) OR coalesce(observed_head,head_sha)=ANY($3) OR head_sha=ANY($3))",
    )
    .bind(repository)
    .bind(numbers)
    .bind(heads)
    .bind(secs(MIN_GAP))
    .execute(db)
    .await?
    .rows_affected())
}

/// The watch state of one pull request as the API, CLI and panels show it.
fn view_sql() -> String {
    format!(
        "jsonb_build_object(
    'number',p.number,'state',p.state,'draft',p.draft,
    'reviewed',p.approved_tree IS NOT NULL AND p.approved_tree=p.pushed_tree,
    'head',coalesce(p.observed_head,p.head_sha),
    'head_moved',coalesce(p.observed_head,p.head_sha)<>p.head_sha,
    'checks',p.ci_checks||jsonb_build_object('state',CASE
        WHEN p.ci_head IS NOT DISTINCT FROM coalesce(p.observed_head,p.head_sha) THEN p.ci_state
        ELSE 'pending' END),
    'mergeable',p.mergeable_state,
    'checked_at',run_ms(p.last_ok_at),'next_check_at',run_ms(p.next_poll_at),
    'problem',CASE WHEN p.failure_class IS NOT NULL THEN jsonb_build_object(
        'kind',p.failure_class,'since',run_ms(p.failure_since)) END,
    -- One the host didn't open is merged on GitHub. The rest is the same.
    'merge',CASE WHEN p.branch IS NOT NULL OR p.state='merged' THEN {} END)",
        super::merge::DISPLAY
    )
}

/// The run's pull request, if the caller owns the run and is a member.
async fn owned(db: &PgPool, login: &str, run: Uuid) -> Api<Uuid> {
    sqlx::query_scalar(
        "SELECT p.id FROM pull_requests p JOIN runs r ON r.id=p.run_id
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=p.project_id AND m.login=c.owner_login
         WHERE p.run_id=$1 AND c.owner_login=$2",
    )
    .bind(run)
    .bind(login)
    .fetch_optional(db)
    .await?
    .ok_or_else(missing)
}

/// The watch state for this run's pull request, for its own operator.
pub(crate) async fn view(db: &PgPool, run: Uuid, login: &str) -> sqlx::Result<Option<Value>> {
    sqlx::query_scalar(&format!(
        "SELECT {} FROM pull_requests p WHERE p.run_id=$2",
        view_sql()
    ))
    .bind(
        crate::vault::closed()
            .await
            .then(|| crate::vault::wait_line(login)),
    )
    .bind(run)
    .fetch_optional(db)
    .await
}

async fn detail(db: &PgPool, run: Uuid, id: Uuid, login: &str) -> Api {
    let mut data = view(db, run, login).await?.ok_or_else(missing)?;
    let recent = since(db, id, 0).await?;
    let skip = recent.len().saturating_sub(20);
    data["transitions"] = json!(recent[skip..]);
    Ok(Json(data))
}

pub(crate) async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    let id = owned(&app.db, &login, run).await?;
    detail(&app.db, run, id, &login).await
}

/// "Check now": read this pull request at once, also after access was lost
/// or it was merged or closed. A rate-limit wait still holds, and two forced
/// reads are at least the minimum gap apart.
pub(crate) async fn check(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    let id = owned(&app.db, &login, run).await?;
    let slot = slot(id);
    let _guard = tokio::time::timeout(Duration::from_secs(30), slot.lock())
        .await
        .map_err(|_| crate::conflict("GitHub is slow to answer. Try again shortly."))?;
    let asked = sqlx::query(
        "UPDATE pull_requests SET next_poll_at=now(),
            parked_revision=CASE WHEN failure_class='access_lost' THEN NULL ELSE parked_revision END
         WHERE id=$1
           AND (failure_class IS DISTINCT FROM 'rate_limited' OR next_poll_at<=now())
           AND (last_read_at IS NULL OR last_read_at<now()-$2*interval '1 second')",
    )
    .bind(id)
    .bind(secs(MIN_GAP))
    .execute(&app.db)
    .await?
    .rows_affected()
        > 0;
    if asked {
        let _ = tokio::time::timeout(Duration::from_secs(40), poll(&app, id)).await;
    }
    detail(&app.db, run, id, &login).await
}

/// The caller's own pull requests in one project, by run, for the sprint
/// card and run page.
pub(crate) async fn project(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
) -> Api {
    let rows: Vec<(Uuid, Value)> = sqlx::query_as(&format!(
        "SELECT p.run_id,{} FROM pull_requests p JOIN runs r ON r.id=p.run_id
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=p.project_id AND m.login=c.owner_login
         WHERE p.project_id=$2 AND c.owner_login=$3 ORDER BY p.created_at DESC LIMIT 200",
        view_sql()
    ))
    .bind(
        crate::vault::closed()
            .await
            .then(|| crate::vault::wait_line(&login)),
    )
    .bind(project)
    .bind(&login)
    .fetch_all(&app.db)
    .await?;
    let map: serde_json::Map<String, Value> = rows
        .into_iter()
        .map(|(run, v)| (run.to_string(), v))
        .collect();
    let notes = super::draft::notes(&app.db, project, &login).await?;
    Ok(Json(json!({ "pull_requests": map, "notes": notes })))
}

/// Projects where the caller should hear that GitHub can't be read: access
/// lost at once, unreachable or rate limited after a while. For project
/// admins and the person who opened the pull request.
pub(crate) async fn attention(db: &PgPool, login: &str) -> sqlx::Result<Vec<(Uuid, String, i64)>> {
    sqlx::query_as(
        "SELECT p.project_id,p.failure_class,floor(extract(epoch FROM min(p.failure_since)))::bigint
         FROM pull_requests p JOIN members m ON m.project_id=p.project_id AND m.login=$1
         WHERE p.state='open' AND p.failure_class IS NOT NULL
           AND (m.role='admin' OR p.opened_by=$1)
           AND (p.failure_class='access_lost' OR p.failure_since<now()-$2*interval '1 second')
         GROUP BY 1,2 ORDER BY 1,2",
    )
    .bind(login)
    .bind(secs(NOTICE_AFTER))
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "example/calculator";

    fn pull(state: &str, merged: bool) -> Value {
        let repo = json!({"full_name": "Example/Calculator"});
        json!({"number": 7, "state": state, "merged": merged, "draft": true,
            "mergeable_state": "unknown",
            "head": {"ref": "sf/b1-x", "sha": "c".repeat(40), "repo": repo},
            "base": {"repo": {"full_name": REPO}}})
    }

    #[test]
    fn only_the_host_pull_request_counts() {
        let (state, draft, head, mergeable) =
            facts(&pull("open", false), REPO, 7, Some("sf/b1-x")).unwrap();
        assert_eq!((state, draft, mergeable), ("open", true, None));
        assert_eq!(head, "c".repeat(40));
        assert_eq!(
            facts(&pull("closed", true), REPO, 7, Some("sf/b1-x"))
                .unwrap()
                .0,
            "merged"
        );
        assert_eq!(
            facts(&pull("closed", false), REPO, 7, Some("sf/b1-x"))
                .unwrap()
                .0,
            "closed"
        );
        assert!(facts(&pull("open", false), REPO, 8, Some("sf/b1-x")).is_none());
        assert!(facts(&pull("open", false), REPO, 7, Some("sf/b1-y")).is_none());
        // One the host didn't open has no branch on record.
        assert!(facts(&pull("open", false), REPO, 7, None).is_some());
        assert!(facts(&pull("open", false), REPO, 8, None).is_none());
        assert!(facts(&pull("open", false), "other/repo", 7, Some("sf/b1-x")).is_none());
        let mut upper = pull("open", false);
        upper["head"]["sha"] = json!("C".repeat(40));
        assert!(facts(&upper, REPO, 7, Some("sf/b1-x")).is_none());
        let mut dirty = pull("open", false);
        dirty["mergeable_state"] = json!("dirty");
        assert_eq!(
            facts(&dirty, REPO, 7, Some("sf/b1-x")).unwrap().3,
            Some("dirty")
        );
        dirty["mergeable_state"] = json!("<script>");
        assert_eq!(facts(&dirty, REPO, 7, Some("sf/b1-x")).unwrap().3, None);
    }

    #[test]
    fn cadence_follows_the_age_of_the_head() {
        assert_eq!(cadence(0.0, true, false), FIRST);
        assert_eq!(cadence(30.0, false, false), FIRST - 30.0);
        assert_eq!(cadence(200.0, false, false), 180.0);
        assert_eq!(cadence(1300.0, false, false), 300.0);
        assert_eq!(cadence(8000.0, false, false), 900.0);
        // Waiting to settle "no CI": read again just after the window.
        assert_eq!(cadence(150.0, false, true), 31.0);
    }

    #[test]
    fn failures_back_off_or_park() {
        let now = 1_800_000_000;
        assert_eq!(retry(Failure::Unreachable, 1, now), Some(300.0));
        assert_eq!(retry(Failure::Unreachable, 2, now), Some(600.0));
        assert_eq!(retry(Failure::Unreachable, 4, now), Some(2400.0));
        assert_eq!(retry(Failure::Unreachable, 5, now), Some(3600.0));
        assert_eq!(retry(Failure::Unreachable, 50, now), Some(3600.0));
        assert_eq!(retry(Failure::RateLimited(None), 1, now), Some(300.0));
        assert_eq!(
            retry(Failure::RateLimited(Some(now + 42)), 1, now),
            Some(42.0)
        );
        assert_eq!(
            retry(Failure::RateLimited(Some(now - 5)), 1, now),
            Some(1.0)
        );
        assert_eq!(
            retry(Failure::RateLimited(Some(now + 9_999)), 1, now),
            Some(3600.0)
        );
        assert_eq!(retry(Failure::AccessLost, 1, now), None);
    }

    fn current(state: &str, head: &str, ci: &str, ci_head: Option<&str>) -> Current {
        Current {
            state: state.into(),
            draft: true,
            head: head.into(),
            ci_state: ci.into(),
            ci_head: ci_head.map(str::to_owned),
            mergeable_state: None,
            failure_class: None,
            head_age: 0.0,
        }
    }

    fn reading(head: &str, ci: &'static str) -> Reading {
        Reading {
            state: "open",
            draft: true,
            head: head.into(),
            mergeable: None,
            checks: Some(Verdict {
                state: ci,
                total: 1,
                done: 1,
                failing: if ci == "red" {
                    vec!["Tests".into()]
                } else {
                    vec![]
                },
            }),
            seen: vec![],
            merge_sha: None,
            settling: false,
        }
    }

    #[test]
    fn a_repeated_reading_changes_nothing() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let kinds = changes;
        assert!(kinds(&current("open", &a, "red", Some(&a)), &reading(&a, "red")).is_empty());
        assert_eq!(
            kinds(
                &current("open", &a, "pending", Some(&a)),
                &reading(&a, "red")
            ),
            vec![("checks", "red".to_owned(), vec!["Tests".to_owned()])]
        );
        // The first reading of a head records its checks even when equal.
        assert_eq!(
            kinds(
                &current("open", &a, "pending", None),
                &reading(&a, "pending")
            ),
            vec![("checks", "pending".to_owned(), vec![])]
        );
        let moved = kinds(
            &current("open", &a, "green", Some(&a)),
            &reading(&b, "green"),
        );
        assert_eq!(moved[0], ("head", b.clone(), vec![]));
        assert_eq!(moved[1].0, "checks");
        let mut closed = reading(&a, "green");
        closed.state = "merged";
        closed.draft = false;
        closed.checks = None;
        closed.mergeable = Some("clean");
        assert_eq!(
            kinds(&current("open", &a, "green", Some(&a)), &closed),
            vec![
                ("state", "merged".to_owned(), vec![]),
                ("draft", "ready".to_owned(), vec![]),
                ("mergeable", "clean".to_owned(), vec![])
            ]
        );
    }
    /// Dependabot's pull request, verified twice, is one row. Merged on GitHub
    /// it is followed once, and one merged before anyone looked never is.
    #[tokio::test]
    async fn merged_on_github_is_followed_once() {
        let Some(cluster) = crate::test_db::Cluster::start() else {
            eprintln!("skipped: no PostgreSQL tools here");
            return;
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await.unwrap();
        let runs: Vec<Uuid> = sqlx::query_scalar(
            "WITH o AS (INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING),
                p AS (INSERT INTO projects(path,name,mode,dev,verify) VALUES('/x','p','small','Local','') RETURNING id,machine_id),
                e AS (INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM p),
                m AS (INSERT INTO members(project_id,login,role) SELECT id,'local','admin' FROM p),
                g AS (INSERT INTO github_projects(project_id,revision,repository,ci,required)
                    SELECT id,1,$1,'advisory','[]' FROM p),
                c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                    SELECT id,'local','x','DEV' FROM p RETURNING id)
             INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
             SELECT c.id,'build','x','Local','true','verified' FROM c,generate_series(1,2) RETURNING id",
        )
        .bind(REPO)
        .fetch_all(&db)
        .await
        .unwrap();
        let source = |head: &str| -> super::super::bot_pr::Source {
            serde_json::from_value(json!({"number": 7, "id": 1, "repository_id": 2,
                "repository": REPO, "base": "b".repeat(40), "head": head, "tree": "c".repeat(40),
                "manifest": "", "lock": "", "package": "x", "section": "", "from": "", "to": "",
                "refs": ""}))
            .unwrap()
        };
        let head = "a".repeat(40);
        let mut one = db.acquire().await.unwrap();
        theirs(&mut one, runs[0], &source(&"d".repeat(40)))
            .await
            .unwrap();
        theirs(&mut one, runs[1], &source(&head)).await.unwrap();
        drop(one);
        let rows: Vec<(Uuid, Uuid, String)> =
            sqlx::query_as("SELECT id,run_id,head_sha FROM pull_requests")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(rows.len(), 1);
        let id = rows[0].0;
        assert_eq!((rows[0].1, rows[0].2.as_str()), (runs[1], head.as_str()));

        let app = crate::test_db::app(db.clone());
        let row = load(&db, id).await.unwrap().unwrap();
        let mut open = reading(&head, "green");
        open.seen = vec![
            serde_json::from_value(json!({"source": "check", "issuer": 15368, "name": "Tests"}))
                .unwrap(),
        ];
        record(&app, &row, open).await.unwrap();
        let mut db_one = db.acquire().await.unwrap();
        let offered = super::super::seen_checks(&mut db_one, row.project_id, REPO)
            .await
            .unwrap();
        drop(db_one);
        assert_eq!(
            offered,
            [json!({"source": "check", "issuer": 15368, "name": "Tests"})]
        );

        let squash = "e".repeat(40);
        let merged = || Reading {
            state: "merged",
            draft: false,
            checks: None,
            merge_sha: Some(squash.clone()),
            ..reading(&head, "green")
        };
        type Merge = (Option<Uuid>, bool, String, String, bool);
        let merges = || {
            sqlx::query_as::<_, Merge>(
                "SELECT grant_id,by_host,merge_sha,tree,next_follow_at IS NOT NULL FROM merges",
            )
            .fetch_all(&db)
        };
        for _ in 0..2 {
            record(&app, &row, merged()).await.unwrap();
            assert_eq!(
                merges().await.unwrap(),
                [(None, false, squash.clone(), "c".repeat(40), true)]
            );
        }
        // On record as merged from before the server followed these.
        sqlx::query("DELETE FROM merges")
            .execute(&db)
            .await
            .unwrap();
        record(&app, &row, merged()).await.unwrap();
        assert!(merges().await.unwrap().is_empty());
    }
}
