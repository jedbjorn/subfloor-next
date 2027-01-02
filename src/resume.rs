//! Work outlives the server process. Every process an agent starts ends with
//! the server; the turn's row stays and the turn goes on from it: after a
//! crash, a power cut, a reboot, an update or a plain restart, after the
//! computer slept through a provider's connection, and after a usage limit.
//! It continues in the same native session where there is one, with a short
//! note, and is never replayed. Reviewed work does the same per step
//! (src/conductor, src/delivery/limits.rs).
use crate::{
    App,
    changes::{About, What},
    connections,
    github::watch::secs,
    loops::{backoff, waits},
    models::{Lead, Policy},
    runner::limits::{Limited, clock, now, provider_name},
};
use anyhow::Result;
use serde_json::{Value, json};
use sqlx::types::Json;
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use uuid::Uuid;

pub(crate) const STOPPED: &str =
    "Stopped: the server went down three times in a row during this turn. Send a message to go on.";
/// The progress line of a turn waiting to go on after a restart.
const AGAIN: &str = "Resuming after a restart";

// ---------- The server's own life ----------

static STOPPING: AtomicBool = AtomicBool::new(false);

/// The server is on its way down: what runs now is continued, not ended.
pub(crate) fn stopping() -> bool {
    STOPPING.load(Ordering::Relaxed)
}

pub(crate) fn stop() {
    STOPPING.store(true, Ordering::Relaxed);
}

/// Record that the server lives, or that it stopped by itself (`clean`).
pub(crate) async fn alive<'e>(db: impl sqlx::PgExecutor<'e>, clean: bool) -> sqlx::Result<()> {
    sqlx::query("UPDATE server_alive SET at=now(),clean=$1")
        .bind(clean)
        .execute(db)
        .await?;
    Ok(())
}

/// The same on the connection that holds the server's database lock. The lock
/// belongs to that session: it is lost when the session ends, which another
/// server could then take, and not when one query fails. An error means that
/// the session no longer answers.
pub(crate) async fn beat(lock: &mut sqlx::PgConnection) -> sqlx::Result<()> {
    use sqlx::Connection;
    if let Err(error) = alive(&mut *lock, false).await {
        lock.ping().await?;
        eprintln!("Could not record that the server lives: {error}");
    }
    Ok(())
}

/// Seconds this computer has spent asleep since it started.
fn asleep() -> i64 {
    if let Some(file) = crate::scheduler::memory::test_override("SF_TEST_ASLEEP") {
        return std::fs::read_to_string(file.trim())
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or_default();
    }
    let read = |clock| {
        let mut at = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes one timespec to a live local.
        unsafe { libc::clock_gettime(clock, &mut at) };
        at.tv_sec
    };
    read(libc::CLOCK_BOOTTIME) - read(libc::CLOCK_MONOTONIC)
}

/// After a boot or a wake the network can be some seconds behind, and not
/// every harness keeps trying that long: wait for a route out, briefly.
pub(crate) async fn network() {
    // Connecting a UDP socket only looks up the route: nothing is sent.
    let routed = || {
        [("0.0.0.0:0", "192.0.2.1:9"), ("[::]:0", "[2001:db8::1]:9")]
            .iter()
            .any(|(own, far)| {
                std::net::UdpSocket::bind(own).is_ok_and(|socket| socket.connect(far).is_ok())
            })
    };
    for _ in 0..60 {
        if stopping() || routed() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

/// The same wait at the server's start, for the work it went down with only.
/// With none left, a new message starts at once, also on a computer that is
/// offline and uses a local model.
pub(crate) async fn reconnect(app: &App, left: &'static str) {
    let left = sqlx::query_scalar::<_, bool>(left);
    if left.fetch_one(&app.db).await.unwrap_or(true) {
        network().await;
    }
}

/// Whether the computer slept since this was taken. A turn that then ends
/// with an error lost its provider's connection to the sleep: it continues.
#[derive(Clone, Copy)]
pub(crate) struct Awake(i64);

impl Awake {
    pub(crate) fn now() -> Self {
        Self(asleep())
    }

    pub(crate) fn slept(self) -> bool {
        asleep() - self.0 >= 30
    }
}

// ---------- Restarts ----------

/// Put every single turn the server went down with back in the queue. A
/// cancelled one ends; one that keeps taking the server down stops.
pub(crate) async fn recover(app: &App) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE runs r SET restarts=restarts+1,crashes=n.crashes,held=NULL,
            status=CASE n.verdict WHEN 'cancelled' THEN 'cancelled' WHEN 'stopped' THEN 'blocked' ELSE 'queued' END,
            resume=CASE n.verdict WHEN 'again' THEN 'restart' ELSE r.resume END,
            interrupted=n.verdict<>'again',
            finished_at=CASE WHEN n.verdict<>'again' THEN now() END,
            progress=CASE n.verdict WHEN 'cancelled' THEN 'Cancelled' WHEN 'stopped' THEN $1 ELSE $2 END
         FROM (SELECT x.id,a.* FROM runs x,after_restart(x.crashes,x.started_at,x.cancel_requested) a
            WHERE x.status='running' AND NOT x.conducted AND x.parent_run IS NULL) n
         WHERE n.id=r.id",
    )
    .bind(STOPPED)
    .bind(AGAIN)
    .execute(&app.db)
    .await?;
    Ok(())
}

/// Queue a turn again whose provider connection did not outlive a sleep.
/// False when it was cancelled or has ended.
pub(crate) async fn after_sleep(app: &App, id: Uuid) -> sqlx::Result<bool> {
    network().await;
    let done = sqlx::query(
        "UPDATE runs SET status='queued',held=NULL,
            resume=CASE WHEN parent_run IS NULL THEN 'sleep' END,
            restarts=restarts+(parent_run IS NOT NULL)::int,
            progress='Resuming after the computer slept'
         WHERE id=$1 AND status='running' AND NOT cancel_requested",
    )
    .bind(id)
    .execute(&app.db)
    .await?;
    Ok(done.rows_affected() == 1)
}

// ---------- What failed and is tried again ----------

/// Seconds to wait after the first failure, and at the longest.
const PAUSE: (f64, f64) = (15.0, 3840.0);
/// So often, about a quarter of an hour in all, before it gives up.
pub(crate) const TRIES: i32 = 6;

/// Leave a row of `table` (it has `tries` and `retry_at`) for a while that
/// grows with each failure, and at least until `at`. False once that was
/// often enough; without `most` it goes on, at the longest wait.
pub(crate) async fn later(
    db: impl sqlx::PgExecutor<'_>,
    table: &'static str,
    id: Uuid,
    most: Option<i32>,
    at: Option<i64>,
) -> sqlx::Result<bool> {
    let left = sqlx::query(&format!(
        "UPDATE {table} SET tries=tries+1,retry_at=greatest(
            now()+($2::float8[])[least(tries+1,cardinality($2))]*interval '1 second',to_timestamp($3))
         WHERE id=$1 AND ($4::int IS NULL OR tries<$4)"
    ))
    .bind(id)
    .bind(waits(secs(PAUSE.0), secs(PAUSE.1)))
    .bind(at.map(|at| at as f64))
    .bind(most)
    .execute(db)
    .await?;
    Ok(left.rows_affected() == 1)
}

/// A loan can return between looks. Waiting for it does not spend a runner retry.
pub(crate) async fn borrowed(
    tx: &mut sqlx::PgConnection,
    table: &'static str,
    id: Uuid,
) -> sqlx::Result<bool> {
    let moved = sqlx::query(&format!(
        "UPDATE {table} SET machine_wait_since=coalesce(machine_wait_since,now()),
            retry_at=now()+$2*interval '1 second'
         WHERE id=$1"
    ))
    .bind(id)
    .bind(secs(PAUSE.0))
    .execute(tx)
    .await?;
    Ok(moved.rows_affected() != 0)
}

// ---------- What a continued turn is told ----------

/// How a turn that already began goes on.
#[derive(sqlx::FromRow)]
pub(crate) struct Resume {
    /// restart, sleep, limit or switch
    pub why: String,
    pub session: Option<Uuid>,
    /// The setup operation of this turn already ran: its receipt.
    pub receipt: Option<String>,
    /// What it had answered in full before the cut (`Inbox::stands`).
    pub earlier: String,
    in_flight: Option<String>,
    last: String,
    /// What the person added while it ran.
    updates: Vec<String>,
    asked: bool,
    pending: bool,
    crashes: i32,
    commands: Option<Json<crate::commands::Access>>,
}

/// None for a turn that starts, also when it was cut off before the model
/// said anything: that one starts from its original message.
pub(crate) async fn load(app: &App, id: Uuid) -> sqlx::Result<Option<Resume>> {
    sqlx::query_as(
        "SELECT r.resume AS why,r.live_session AS session,r.in_flight,
            CASE WHEN r.setup_taken THEN r.answer END AS receipt,
            CASE WHEN r.setup_taken THEN '' ELSE r.answer END AS earlier,
            r.live_message AS last,r.crashes,r.commands,
            ARRAY(SELECT body FROM (
                SELECT i.body,i.created_at FROM run_inputs i WHERE i.run_id=r.id AND i.status='accepted'
                UNION ALL
                SELECT coalesce(q.exchange,'Answer to “'||(q.fields#>>'{0,question}')||'”: '||q.answers::text),q.submitted_at
                FROM run_questions q WHERE q.run_id=r.id AND q.answers IS NOT NULL
             ) said ORDER BY created_at) AS updates,
            EXISTS(SELECT FROM run_questions q WHERE q.run_id=r.id AND q.status='interrupted') AS asked,
            EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id AND j.state IN ('queued','running'))
              OR EXISTS(SELECT FROM research_runs x WHERE x.parent_run_id=r.id AND x.status IN ('queued','running')) AS pending
         FROM runs r WHERE r.id=$1 AND r.resume IS NOT NULL AND (r.began OR r.setup_taken OR r.in_flight IS NOT NULL)",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await
}

impl Resume {
    /// The command access the turn started with.
    pub(crate) fn commands(&self) -> Option<crate::commands::Access> {
        self.commands.as_ref().map(|c| c.0)
    }

    /// The short note the turn goes on with, in its own session or, when
    /// there is none to go on in, before its original message.
    pub(crate) fn note(&self) -> String {
        let mut note = String::from(match self.why.as_str() {
            "sleep" => "The computer slept during this turn and it was cut off.",
            "limit" => "This turn paused at a usage limit.",
            "switch" => "Another model started this turn. It could not go on, and it is yours now.",
            _ => "The server restarted during this turn.",
        });
        note += " Look at what is already done, then go on. Commands you had running have ended. What you saved through the app is saved. If your last action reached outside it and this checkout (a command on a machine, GitHub), look whether it already happened before you do it again.\n";
        if self.why == "restart" && self.crashes > 1 {
            note += "It is not the first time in a row. If something you ran took the server down, do it another way.\n";
        }
        if self.pending {
            note += "Your background jobs and research run again by themselves. Do not start them twice.\n";
        }
        if self.asked {
            note += "A command that waited for the person was closed. Try it again if you still need it.\n";
        }
        if let Some(operation) = &self.in_flight {
            note += &format!(
                "This operation was under way, so its result is unknown. Look at the machine before you choose it again:\n{operation}\n"
            );
        }
        if self.session.is_none() {
            for update in &self.updates {
                note += &format!("Operator update: {update}\n");
            }
            if !self.last.trim().is_empty() {
                note += &format!("Your last words before the cut:\n{}\n", self.last.trim());
            }
        }
        note
    }
}

/// Digest the changing parts without storing private prompt text.
pub(crate) fn mark(parts: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part.as_bytes());
        hash.update([0]);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

// ---------- Usage limits ----------

/// The latest reset of a window recorded at its limit for this login.
pub(crate) async fn stored_reset(app: &App, login: &str, provider: &str) -> Option<i64> {
    sqlx::query_scalar::<_, Option<i64>>(
        "SELECT max(reset_at) FROM rate_windows WHERE login=$1 AND provider=$2 AND used>=100
           AND reset_at > extract(epoch FROM now())::bigint",
    )
    .bind(login)
    .bind(provider)
    .fetch_one(&app.db)
    .await
    .ok()
    .flatten()
}

/// When the limit just met resets, if anyone knows: the provider's own word,
/// a stored reading, or for Codex a fresh one, which costs nothing. A reset
/// already past says nothing.
pub(crate) async fn reset(app: &App, login: &str, limit: &Limited) -> Option<i64> {
    if let Some(at) = limit.reset_at.filter(|at| *at > now()) {
        return Some(at);
    }
    if limit.provider == "codex" {
        crate::models::reserve::read_again(app, login).await;
    }
    stored_reset(app, login, &limit.provider).await
}

/// Seconds until the next try when no reset is known: a quarter of an hour,
/// then twice as long each time, at most four hours.
pub(crate) fn gap(tries: i32) -> i64 {
    let first = crate::scheduler::memory::test_override("SF_LIMIT_RETRY")
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(900.0);
    backoff(tries.max(0) + 1, first, 16.0 * first, None).unwrap_or(first) as i64
}

/// When a model can work, as far as anyone knows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Back {
    Now,
    At(i64),
    /// At its limit, and nobody said until when.
    Unknown,
    /// Signed out, no longer there, or passed over.
    Gone,
}

impl Back {
    pub(crate) fn limited(reset: Option<i64>) -> Self {
        reset.map_or(Self::Unknown, Self::At)
    }
}

/// Who waits beside the work, and so what it may do by itself.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Way {
    /// A person's chat stays on its own model, the first in the list, and
    /// offers the next one that can work.
    Offer,
    /// Work nobody sits beside goes on with the first that can.
    MoveOn,
}

/// What becomes of work whose model met its limit or is gone. The numbers
/// are places in the list.
#[derive(PartialEq, Debug)]
pub(crate) enum Next {
    Go(usize),
    /// Until `at`, when that one is back (`reset`) or is tried again.
    Wait {
        on: usize,
        at: i64,
        reset: Option<i64>,
        offer: Option<usize>,
    },
    /// Nothing to go on with, and nothing that comes back.
    Stop,
}

/// The one place that decides it, for chats, reviewed work, turns that mark
/// and the live drive; each stores the outcome its own way. `leads` is in
/// order of preference. `again`: the next try where no reset is known.
pub(crate) fn next<'l>(
    way: Way,
    leads: impl IntoIterator<Item = &'l (Lead, Back)>,
    again: i64,
) -> Next {
    let now = now();
    let backs: Vec<Back> = leads
        .into_iter()
        .map(|(_, back)| match back {
            Back::At(at) if *at <= now => Back::Now,
            back => *back,
        })
        .collect();
    let free = backs.iter().position(|back| *back == Back::Now);
    let wait = |on: usize, offer| {
        let reset = match backs[on] {
            Back::At(at) => Some(at),
            _ => None,
        };
        let at = reset.unwrap_or(again);
        Next::Wait {
            on,
            at,
            reset,
            offer,
        }
    };
    match (way, free) {
        (Way::Offer, offer) if !backs.is_empty() => wait(0, offer.filter(|n| *n > 0)),
        (Way::MoveOn, Some(free)) => Next::Go(free),
        _ => {
            let back = backs.iter().enumerate().filter_map(|(n, back)| match back {
                Back::At(at) => Some((*at, n)),
                Back::Unknown => Some((again, n)),
                Back::Now | Back::Gone => None,
            });
            back.min().map_or(Next::Stop, |(_, on)| wait(on, None))
        }
    }
}

/// The one line a person sees while work waits on a limit. `seat`: whose
/// step it is, in reviewed work.
pub(crate) fn pause_line(seat: &str, provider: &str, reset: Option<i64>, again: i64) -> String {
    let name = provider_name(provider);
    let paused = match seat {
        "" => "Paused".to_owned(),
        seat => format!("{seat} paused"),
    };
    match reset {
        Some(at) => format!(
            "{paused}: {name} usage limit until {}. It goes on by itself then, or now on another model.",
            clock(at)
        ),
        None => format!(
            "{paused}: {name} hit its usage limit and did not say when it resets. It tries again by itself at {}, or goes on now on another model.",
            clock(again)
        ),
    }
}

#[derive(sqlx::FromRow)]
struct Turn {
    login: String,
    #[sqlx(flatten)]
    lead: Lead,
    policy: Option<Json<Policy>>,
    until: Option<Json<BTreeMap<String, i64>>>,
    declined: Json<Vec<Lead>>,
    personal: bool,
    tries: i32,
    progressed: bool,
}

/// Only ordinary submissions and the turns that results wake get job
/// follow-ups (api::enqueue). ADM setup
/// and DevOps have their own grants. An ADM turn a role's message woke has
/// the grant without a person. Answer wakes are host-started too.
const TURN: &str = "SELECT c.owner_login AS login,r.provider,r.model,r.effort,r.lead_policy AS policy,
            (r.job_follow_up AND r.job_parent IS NULL AND r.release_news IS NULL OR (c.role='ADM' AND r.setup_grant IS NOT NULL AND r.role_message IS NULL)
                OR EXISTS(SELECT FROM ops_requests WHERE run_id=r.id AND started_by='owner'))
                AND NOT EXISTS(SELECT FROM question_answers WHERE run_id=r.id AND place='woke') AS personal,
            coalesce(r.limited->'declined','[]') || coalesce(nullif(r.limited->'offer','null'),'[]') AS declined,
            r.limited->'until' AS until,r.limit_tries AS tries,now()-r.started_at>interval '10 minutes' AS progressed
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 AND r.status='running' AND r.delivery IS NULL AND NOT r.cancel_requested";

/// A person's turn always waits on its own model. Only an explicit Continue
/// can take the offer. Unattended work still takes the first lead back.
pub(crate) async fn limited(app: &App, id: Uuid, limit: &Limited) -> Result<bool> {
    let Some(turn) = sqlx::query_as::<_, Turn>(TURN)
        .bind(id)
        .fetch_optional(&app.db)
        .await?
    else {
        return Ok(false);
    };
    let known = reset(app, &turn.login, limit).await;
    let tries = if turn.progressed { 0 } else { turn.tries };
    let again = now() + gap(tries);
    let mut until = turn.until.map(|u| u.0).unwrap_or_default();
    until.retain(|_, at| *at > now());
    until.insert(turn.lead.meter(), known.unwrap_or(again));
    let mut leads = vec![(turn.lead.clone(), Back::limited(known))];
    let profile = connections::profile(app, &turn.login).await?;
    let mut vault = None;
    for lead in turn.policy.iter().flat_map(|p| p.0.leads()) {
        let meter = lead.meter();
        let back = if meter == turn.lead.meter() {
            Back::limited(known)
        } else if !crate::models::defaults::reachable(app, &turn.login, profile.as_deref(), lead)
            .await
        {
            if !turn.personal
                && !until.contains_key(&meter)
                && crate::models::defaults::vault_waits(app, &turn.login, lead).await
                && stored_reset(app, &turn.login, &lead.provider)
                    .await
                    .is_none()
            {
                vault.get_or_insert_with(|| lead.clone());
            }
            Back::Gone
        } else {
            let at = match until.get(&meter) {
                Some(at) => Some(*at),
                None => stored_reset(app, &turn.login, &lead.provider).await,
            };
            at.map_or(Back::Now, Back::At)
        };
        leads.push((lead.clone(), back));
    }
    let way = if turn.personal {
        Way::Offer
    } else {
        Way::MoveOn
    };
    let choice = next(way, &leads, again);
    let vault = vault.filter(|_| !matches!(choice, Next::Go(_)));
    let (go, on, at, reset, offer) = match choice {
        _ if vault.is_some() => (true, 0, now(), None, None),
        Next::Go(on) => (true, on, now(), None, None),
        Next::Wait {
            on,
            at,
            reset,
            offer,
        } => (false, on, at, reset, offer),
        Next::Stop => return Ok(false),
    };
    let lead = vault.as_ref().unwrap_or(&leads[on].0);
    // A previous unanswered offer counts as declined on a reset (TURN).
    let offer = offer
        .map(|n| &leads[n].0)
        .filter(|lead| !turn.declined.contains(lead));
    let moved = lead.provider != turn.lead.provider || lead.model != turn.lead.model;
    let reason = moved.then_some(crate::delivery::limits::AFTER_LIMIT);
    let progress = if vault.is_some() {
        "Queued".into()
    } else if go {
        format!(
            "Goes on with {} after {}'s usage limit",
            provider_name(&lead.provider),
            provider_name(&limit.provider)
        )
    } else {
        pause_line("", &lead.provider, reset, at)
    };
    let done = sqlx::query(
        "UPDATE runs SET status=CASE WHEN $2 THEN 'queued' ELSE 'blocked' END,
            finished_at=CASE WHEN NOT $2 THEN now() END,resume_at=CASE WHEN NOT $2 THEN to_timestamp($3) END,
            resume='limit',held=NULL,progress=$4,provider=$5,model=$6,effort=$7,
            route_reason=coalesce($8,route_reason),live_session=CASE WHEN $9 THEN NULL ELSE live_session END,
            limit_tries=$10,limited=$11
         WHERE id=$1 AND status='running' AND NOT cancel_requested",
    )
    .bind(id)
    .bind(go)
    .bind(at as f64)
    .bind(progress)
    .bind(&lead.provider)
    .bind(&lead.model)
    .bind(&lead.effort)
    .bind(reason)
    .bind(moved)
    .bind(if vault.is_some() { turn.tries } else if known.is_some() { 0 } else { tries + 1 })
    .bind(json!({"provider":lead.provider,"reset_at":reset,"until":until,
                 "offer":offer,"declined":turn.declined}))
    .execute(&app.db)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// A single turn failed, and its model is gone: it is signed out or no longer
/// listed. It goes on with the next one behind it. False when the failure
/// stands.
pub(crate) async fn next_default(app: &App, id: Uuid) -> Result<bool> {
    use crate::models::defaults::{name, usable, vault_waits};
    let Some(turn) = sqlx::query_as::<_, Turn>(TURN)
        .bind(id)
        .fetch_optional(&app.db)
        .await?
    else {
        return Ok(false);
    };
    let Some(Json(policy)) = turn.policy else {
        return Ok(false);
    };
    let profile = connections::profile(app, &turn.login).await?;
    let home = profile.as_deref();
    if usable(app, &turn.login, home, &turn.lead).await {
        return Ok(false);
    }
    let mut leads = Vec::new();
    let mut vault = None;
    for lead in policy.leads().filter(|l| **l != turn.lead) {
        let back = match usable(app, &turn.login, home, lead).await {
            true => Back::Now,
            false => Back::Gone,
        };
        leads.push((lead.clone(), back));
        if back == Back::Now {
            break;
        }
        if vault.is_none() && vault_waits(app, &turn.login, lead).await {
            vault = Some(lead.clone());
        }
    }
    let ready = match next(Way::MoveOn, &leads, 0) {
        Next::Go(on) => Some(&leads[on].0),
        _ => None,
    };
    if let Some(lead) = ready.or(vault.as_ref()) {
        let reason = format!(
            "{} is not available. Using {}, the next {}.",
            name(&turn.lead),
            name(lead),
            if policy.fallback.standard {
                "default"
            } else {
                "fallback"
            }
        );
        let done = sqlx::query(
            "UPDATE runs SET status='queued',resume='switch',held=NULL,live_session=NULL,
                provider=$2,model=$3,effort=$4,route_reason=$5,progress=$6
             WHERE id=$1 AND status='running' AND NOT cancel_requested",
        )
        .bind(id)
        .bind(&lead.provider)
        .bind(&lead.model)
        .bind(&lead.effort)
        .bind(&reason)
        .bind(if ready.is_some() { &reason } else { "Queued" })
        .execute(&app.db)
        .await?;
        return Ok(done.rows_affected() == 1);
    }
    Ok(false)
}

/// The person answers a single turn paused at a limit: go on now with a
/// model, or keep waiting. None when `id` is no such turn.
pub(crate) async fn answer(
    app: &App,
    login: &str,
    id: Uuid,
    lead: Option<&Lead>,
) -> crate::Api<Option<Value>> {
    #[derive(sqlx::FromRow)]
    struct Paused {
        waiting: bool,
        offer: Option<Json<Lead>>,
        policy: Option<Json<Policy>>,
        #[sqlx(flatten)]
        lead: Lead,
    }
    const PAUSED: &str = "SELECT r.provider,r.model,r.effort,
            nullif(r.limited->'offer','null') AS offer,
            coalesce(r.lead_policy->'original',r.lead_policy) AS policy,
            (r.resume_at IS NOT NULL AND r.status='blocked') AS waiting
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 AND c.owner_login=$2 AND r.delivery IS NULL AND r.limited IS NOT NULL
           AND (c.project_id IS NULL OR EXISTS(SELECT FROM members m WHERE m.project_id=c.project_id AND m.login=$2))";
    let Some(turn) = sqlx::query_as::<_, Paused>(PAUSED)
        .bind(id)
        .bind(login)
        .fetch_optional(&app.db)
        .await?
    else {
        return Ok(None);
    };
    let over = || crate::conflict("This turn is no longer paused. Check the latest turn.");
    if !turn.waiting {
        return Err(over());
    }
    let done = if let Some(lead) = lead {
        let offered = turn.offer.as_deref() == Some(lead);
        // A preset can name the CLI default or a model absent from its
        // picker. Only the exact stored offer can bypass the manual picker.
        if !offered {
            crate::delivery::limits::listed(app, login, id, lead).await?;
        }
        // DevOps and automatic follow-ups inherit the policy verbatim.
        // Put the accepted model first without losing the way back.
        let policy = turn.policy.filter(|_| offered).map(|Json(original)| {
            let mut active = json!(original.clone().prefer(lead.clone()));
            if original.primary != *lead {
                active["original"] = json!(original);
            }
            active
        });
        let moved = lead.provider != turn.lead.provider || lead.model != turn.lead.model;
        sqlx::query(
            "UPDATE runs r SET status=CASE WHEN free THEN 'queued' ELSE r.status END,
                resume_at=CASE WHEN NOT free THEN now() END,finished_at=CASE WHEN NOT free THEN r.finished_at END,
                resume=CASE WHEN $6 THEN 'switch' ELSE resume END,provider=$2,model=$3,effort=$4,
                model_override=CASE WHEN $8 THEN model_override ELSE true END,
                lead_policy=$9,route_reason=CASE WHEN $6 THEN $5 ELSE route_reason END,limit_tries=0,
                limited=CASE WHEN $8 THEN (limited-'offer')||jsonb_build_object('first',$9::jsonb#>'{original,primary}') END,
                session_reason=CASE WHEN $6 THEN 'limit_continue' ELSE session_reason END,
                live_session=CASE WHEN $6 THEN NULL ELSE live_session END,progress=$7
             FROM (SELECT NOT EXISTS(SELECT FROM runs o JOIN runs mine ON mine.conversation_id=o.conversation_id
                WHERE mine.id=$1 AND o.parent_run IS NULL AND o.status IN ('queued','running')) AS free) f
             WHERE r.id=$1 AND r.status='blocked' AND r.resume_at IS NOT NULL AND NOT r.cancel_requested
               AND (NOT $8 OR r.limited->'offer'=$10)",
        )
        .bind(id)
        .bind(&lead.provider)
        .bind(&lead.model)
        .bind(&lead.effort)
        .bind(crate::delivery::limits::BY_YOU)
        .bind(moved)
        .bind(format!("Goes on with {}", provider_name(&lead.provider)))
        .bind(offered)
        .bind(policy)
        .bind(Json(lead))
        .execute(&app.db)
        .await?
    } else {
        sqlx::query(
            "UPDATE runs SET limited=(limited-'offer')||jsonb_build_object('choice','wait',
                'declined',coalesce(limited->'declined','[]') || coalesce(nullif(limited->'offer','null'),'[]'))
             WHERE id=$1 AND status='blocked' AND resume_at IS NOT NULL",
        )
        .bind(id)
        .execute(&app.db)
        .await?
    };
    if done.rows_affected() == 0 {
        return Err(over());
    }
    app.changed_in(What::of(id).on(About::Queue));
    Ok(Some(json!({"ok":true})))
}

/// Work paused at a limit goes on one at a time, so a reset never starts
/// everything that waited for it in the same second.
pub(crate) const APART: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(why: &str) -> Resume {
        Resume {
            why: why.into(),
            session: Some(Uuid::nil()),
            receipt: None,
            earlier: String::new(),
            in_flight: None,
            last: "Halfway there.".into(),
            updates: vec!["use euros".into()],
            asked: false,
            pending: false,
            crashes: 1,
            commands: None,
        }
    }

    /// One clean-up or one query that fails never ends the server. Losing the
    /// session that holds its lock does.
    #[tokio::test]
    async fn only_a_lost_lock_ends_the_server() -> sqlx::Result<()> {
        let Some(cluster) = crate::test_db::Cluster::start() else {
            eprintln!("lock test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await?;
        let mut lock = db.acquire().await?.detach();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut lock)
            .await?;
        sqlx::raw_sql(
            "ALTER TABLE outputs RENAME TO away_outputs; ALTER TABLE diagnostics_audit RENAME TO away_audit;
             INSERT INTO projects(path,name,mode,dev,verify) VALUES ('/nowhere','one','small','Local','');
             INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
             INSERT INTO operators(login) VALUES ('tester');
             INSERT INTO members(project_id,login,role) SELECT id,'tester','admin' FROM projects;
             INSERT INTO background_jobs(project_id,owner_login,request_key,label,tree,timeout_seconds,argv,state,finished_at,log)
                SELECT id,'tester',gen_random_uuid(),'Old','',60,'{true}','succeeded',now()-interval '2 days','x' FROM projects;",
        )
        .execute(&db)
        .await?;
        crate::clear(&crate::test_db::app(db.clone())).await;
        assert!(
            sqlx::query_scalar::<_, bool>("SELECT log IS NULL FROM background_jobs")
                .fetch_one(&db)
                .await?
        );
        sqlx::query("ALTER TABLE server_alive RENAME TO away_alive")
            .execute(&db)
            .await?;
        assert!(alive(&mut lock, false).await.is_err());
        beat(&mut lock).await?;
        sqlx::query("SELECT pg_terminate_backend($1)")
            .bind(pid)
            .execute(&db)
            .await?;
        assert!(beat(&mut lock).await.is_err());
        Ok(())
    }

    #[test]
    fn a_native_session_gets_only_the_note_and_a_new_one_what_was_said() {
        let mut r = cut("restart");
        let note = r.note();
        assert!(
            note.starts_with("The server restarted during this turn. Look at what is already done")
        );
        assert!(!note.contains("euros") && !note.contains("Halfway"));
        r.session = None;
        assert!(r.session.is_none());
        let note = r.note();
        assert!(note.contains("Operator update: use euros") && note.contains("Halfway there."));
        r.crashes = 2;
        assert!(r.note().contains("took the server down"));
        assert!(
            cut("limit")
                .note()
                .starts_with("This turn paused at a usage limit.")
        );
    }

    #[test]
    fn a_chat_offers_and_other_work_moves_on() {
        let lead = |model: &str| Lead {
            provider: "codex".into(),
            model: Some(model.into()),
            effort: None,
        };
        let all = |backs: &[Back]| -> Vec<_> {
            backs.iter().map(|back| (lead("example"), *back)).collect()
        };
        let (soon, late, again) = (now() + 60, now() + 600, now() + 900);
        let wait = |on, at, reset, offer| Next::Wait {
            on,
            at,
            reset,
            offer,
        };
        for (backs, offer, move_on) in [
            (
                all(&[Back::At(late), Back::Gone, Back::Now]),
                wait(0, late, Some(late), Some(2)),
                Next::Go(2),
            ),
            (
                all(&[Back::Unknown, Back::At(late), Back::At(soon)]),
                wait(0, again, None, None),
                wait(2, soon, Some(soon), None),
            ),
            (
                all(&[Back::Unknown, Back::At(1)]),
                wait(0, again, None, Some(1)),
                Next::Go(1),
            ),
        ] {
            assert_eq!(next(Way::Offer, &backs, again), offer);
            assert_eq!(next(Way::MoveOn, &backs, again), move_on);
        }
        assert_eq!(next(Way::MoveOn, &all(&[Back::Gone]), again), Next::Stop);
    }

    #[test]
    fn unknown_resets_are_tried_with_growing_gaps() {
        assert_eq!([gap(0), gap(1), gap(4), gap(9)], [900, 1800, 14400, 14400]);
        assert!(
            pause_line("", "claude", Some(now() + 60), 0)
                .starts_with("Paused: Claude Code usage limit until ")
        );
        let line = pause_line("DEV unit 2", "codex", None, now() + 900);
        assert!(line.starts_with("DEV unit 2 paused: Codex hit its usage limit"));
        assert!(line.contains("tries again by itself at ") && !line.contains('\n'));
        assert_ne!(mark(&["a", "b"]), mark(&["ab", ""]));
    }
}
