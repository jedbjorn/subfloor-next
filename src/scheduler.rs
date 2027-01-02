//! Several model turns at once. The scheduler admits a queued run when every
//! limit below allows it and otherwise leaves it queued with a reason a
//! person can read:
//! - turns at once on the server: the owner's choice, else
//!   (total memory − 8 GiB) / 2 GiB rounded, at most two per processor,
//!   between 1 and 32 (4 on 16 GB);
//! - memory: nothing new while less than 2 GiB is available or the host
//!   reports memory pressure; a person's own turn may start down to 1 GiB;
//! - processors: background work waits while they are overloaded and
//!   something is already running;
//! - seats: one turn per named agent. A chat's own turn waits for its
//!   agent. A step of reviewed work goes back to the agent it had when that
//!   one is free, else to any free one of its role;
//! - one turn per chat, as the `one_active_turn` index already holds; a
//!   chat's compaction counts as its turn (`crate::compaction`);
//! - none of a CLI's turns while that CLI is being updated.
//!
//! A person's turn (Ask, a chat Build, ADM, DevOps) goes first, then sprint
//! and reviewed Build steps and turns a role's message woke, then
//! maintenance and job follow-ups. Background
//! work fills at most cap − 1 slots, so a question never waits behind a
//! sprint. Within a level, turns waiting at least three minutes go by age.
//! Other turns favor people without a running turn, then projects with fewer
//! running turns, then age. A run takes its seat at admission and gives it
//! back when it ends (migration 0067); a draining seat takes nothing new.
//!
//! Background jobs and subagents start by the same live readings ([`room`]).
//! Jobs have their own number at once, sized from the host too.
//!
//! A host step (a check, a Live drive, recording the outcome) runs no model:
//! it takes no seat and no turn and waits for no CLI, only for memory and the
//! processors. Checks and drives then run one at a time per dev machine
//! (`runner::dev::lease`). Integration checks and CLI updates
//! have their own loops here. A CLI update still waits until no turn of that
//! CLI is queued or running: every model call holds [`cli`] for reading.
//! Only a scratch server takes the test overrides `SF_MAX_TURNS`,
//! `SF_MAX_CHECKS`, `SF_MAX_JOBS` and those in [`memory`].
pub(crate) mod memory;
pub(crate) mod subagents;

use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad,
    changes::{About, What},
    denied,
    loops::{AGAIN, On, run_loop},
};
use axum::{
    Json, Router,
    extract::{Extension, State},
    routing::get,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    sync::{Notify, RwLock, watch},
    task::JoinSet,
};
use uuid::Uuid;

/// The turn caps the owner can pick. Empty means sized from the host.
pub(crate) const CHOICES: [usize; 10] = [1, 2, 3, 4, 6, 8, 12, 16, 24, 32];
const MOST: usize = 32;
const FLOOR_MB: u64 = 2048;
const INTERACTIVE_FLOOR_MB: u64 = 1024;
const PRESSURE: f64 = 10.0;
/// Runnable tasks per processor above which background work waits.
const LOAD: f64 = 1.5;
/// Memory set aside for each turn just admitted, before the host can show
/// the new process.
const RESERVE_MB: u64 = 512;
/// The same for a background job, which may be a build.
const JOB_RESERVE_MB: u64 = 2048;
/// How long a new process takes to show in the readings.
const SETTLING: Duration = Duration::from_secs(15);
/// Until the next look while something waits for what no news tells of.
pub(crate) const LOOK: Duration = Duration::from_secs(5);
const FIRST_TURN_MS: i64 = 3 * 60 * 1000;

// ---------- Settings ----------

pub(crate) struct Settings {
    pub total_mb: Option<u64>,
    test_turns: Option<usize>,
    pub checks: usize,
    pub jobs: usize,
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();

fn cap(name: &str) -> Option<usize> {
    memory::test_override(name)?
        .trim()
        .parse()
        .ok()
        .filter(|n| (1..=MOST).contains(n))
}

/// How many of something needing `each` MiB fit beside the 8 GiB kept for
/// everything else.
fn fit(mb: u64, each: f64) -> usize {
    ((mb as f64 - 8192.0) / each).round().max(1.0) as usize
}

pub(crate) fn auto_turns(total_mb: Option<u64>, cores: usize) -> usize {
    total_mb.map_or(2, |mb| fit(mb, 2048.0).min(cores * 2).clamp(1, MOST))
}

/// The server-wide ceiling for subagents. Allow two per processor, as
/// far as the machine's memory goes. Live readings govern each start.
fn auto_sub_agents(total_mb: Option<u64>, cores: usize) -> usize {
    total_mb.map_or(1, |mb| fit(mb, 512.0).min(cores * 2).max(1))
}

pub(crate) fn sub_agents() -> usize {
    memory::test_reading("SF_MAX_SUBAGENTS")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or_else(|| auto_sub_agents(settings().total_mb, memory::cores()))
}

/// Checks at once: 1 on 16 GB, 2 on 32 GB, more with memory and processors.
fn auto_checks(total_mb: Option<u64>, cores: usize) -> usize {
    total_mb.map_or(1, |mb| {
        (((mb + 10 * 1024) / (16 * 1024)) as usize)
            .min(cores / 2)
            .clamp(1, MOST)
    })
}

/// Background jobs at once: 1 on a 16 GB machine with four processors.
fn auto_jobs(total_mb: Option<u64>, cores: usize) -> usize {
    total_mb.map_or(1, |mb| fit(mb, 8192.0).min(cores / 4).clamp(1, MOST))
}

pub(crate) fn settings() -> &'static Settings {
    SETTINGS.get_or_init(|| {
        let total_mb = memory::total_mb();
        Settings {
            total_mb,
            test_turns: cap("SF_MAX_TURNS"),
            checks: cap("SF_MAX_CHECKS").unwrap_or_else(|| auto_checks(total_mb, memory::cores())),
            jobs: cap("SF_MAX_JOBS").unwrap_or_else(|| auto_jobs(total_mb, memory::cores())),
        }
    })
}

impl Settings {
    /// The cap in effect and where it comes from.
    fn turns(&self, owner: Option<i32>) -> (usize, &'static str) {
        if let Some(n) = owner.filter(|n| *n >= 1) {
            (n as usize, "owner")
        } else if let Some(n) = self.test_turns {
            (n, "test")
        } else {
            (auto_turns(self.total_mb, memory::cores()), "host")
        }
    }
}

// ---------- Live readings ----------

/// What was admitted in the last moments, and the memory set aside for it.
static RECENT: Mutex<Vec<(Instant, u64)>> = Mutex::new(Vec::new());

fn starting(mb: u64) {
    // A test that fixes the readings has nothing to wait for.
    if memory::test_override("SF_MEMORY_AVAILABLE").is_none() {
        let mut recent = RECENT.lock().expect("recent starts");
        recent.push((Instant::now(), mb));
    }
}

/// How long a started VM takes to fill the memory it boots with.
const BOOTING: Duration = Duration::from_secs(60);

/// Set the memory of a VM aside while it starts, if this server can carry it
/// beside what runs.
pub(crate) fn carry(mb: u64) -> bool {
    let mut recent = RECENT.lock().expect("recent starts");
    let held = settling(&mut recent, Instant::now());
    let fits = memory::available_mb().is_none_or(|free| free.saturating_sub(held) >= mb + FLOOR_MB);
    if fits && memory::test_override("SF_MEMORY_AVAILABLE").is_none() {
        recent.push((Instant::now() + BOOTING - SETTLING, mb));
    }
    fits
}

fn settling(recent: &mut Vec<(Instant, u64)>, now: Instant) -> u64 {
    recent.retain(|(at, _)| now.duration_since(*at) < SETTLING);
    recent.iter().map(|(_, mb)| mb).sum()
}

/// Memory available now, less what just started and does not show yet.
fn available() -> Option<u64> {
    let held = settling(&mut RECENT.lock().expect("recent starts"), Instant::now());
    memory::available_mb().map(|mb| mb.saturating_sub(held))
}

/// Whether background work may start by the live readings alone. The
/// processors only hold it while something of ours is `busy`, so a host kept
/// busy by others still gets its work done, one at a time.
fn ready(
    available: Option<u64>,
    pressure: Option<f64>,
    load: Option<f64>,
    busy: bool,
) -> Result<(), Wait> {
    if available.is_some_and(|mb| mb < FLOOR_MB) || pressure.is_some_and(|p| p > PRESSURE) {
        return Err(Wait::Memory);
    }
    if busy && load.is_some_and(|l| l > LOAD) {
        return Err(Wait::Processor);
    }
    Ok(())
}

/// Whether this host has room for background work now.
fn room(busy: bool) -> bool {
    ready(available(), memory::pressure(), memory::load(), busy).is_ok()
}

/// Whether one more background job may start beside `running` others.
pub(crate) fn job_room(running: usize) -> bool {
    let busy = running > 0 || !RUNNING.lock().expect("running turns").is_empty();
    running < settings().jobs && room(busy)
}

/// Whether a chat may write its closing note now (`crate::position`). A
/// person waits for one that a new chat asked for; it is as small as a turn.
pub(crate) fn closing_room(idle: bool) -> bool {
    let room = if idle {
        room(!RUNNING.lock().expect("running turns").is_empty())
    } else {
        available().is_none_or(|mb| mb >= INTERACTIVE_FLOOR_MB)
    };
    if room {
        starting(RESERVE_MB);
    }
    room
}

/// A background job starts now: set its memory aside until it shows.
pub(crate) fn job_starting() {
    starting(JOB_RESERVE_MB);
}

/// Whether one more research run may start, beside others when `running`.
pub(crate) fn research_room(running: bool) -> bool {
    room(running || !RUNNING.lock().expect("running turns").is_empty())
}

/// A research run starts now: set its memory aside until it shows.
pub(crate) fn research_starting() {
    starting(RESERVE_MB);
}

// ---------- Admission (pure) ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Class {
    /// A person's own turn: Ask, a chat Build, ADM, DevOps.
    Interactive = 0,
    /// A sprint or a reviewed Build, or a turn a role's message or the server woke.
    Steps = 1,
    /// Maintenance and job follow-ups.
    Upkeep = 2,
}

impl Class {
    fn from(n: i32) -> Self {
        match n {
            0 => Self::Interactive,
            1 => Self::Steps,
            _ => Self::Upkeep,
        }
    }
}

/// A queued run as admission sees it.
#[derive(Clone, Debug)]
pub(crate) struct Queued {
    pub id: Uuid,
    pub created: i64,
    pub queued_at: i64,
    pub project: Option<Uuid>,
    pub sprint: Option<Uuid>,
    pub solo: bool,
    pub conversation: Uuid,
    pub login: String,
    pub role: String,
    /// The open lanes of the role in the project; None when the role takes
    /// no seat (ADM, DevOps).
    pub seats: Option<Vec<i32>>,
    /// The selected or already assigned seat.
    pub previous: Option<i32>,
    /// A step of reviewed work: any free seat will do when `previous` is
    /// busy. A chat's own turn waits for that exact one.
    pub step: bool,
    /// A step no model runs in.
    pub host: bool,
    pub provider: String,
    pub class: Class,
}

/// A running run as admission sees it.
#[derive(Clone, Debug)]
pub(crate) struct Running {
    pub project: Option<Uuid>,
    pub sprint: Option<Uuid>,
    pub conversation: Uuid,
    pub login: String,
    pub role: String,
    pub lane: Option<i32>,
    pub host: bool,
    pub class: Class,
}

pub(crate) struct Limits {
    pub turns: usize,
    pub available_mb: Option<u64>,
    pub pressure: Option<f64>,
    pub load: Option<f64>,
    /// CLIs being updated now.
    pub updating: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    Chat,
    Update(String),
    /// Solo: the role has one turn at a time.
    Role(String),
    Seat(String),
    Assigned(String, i32),
    Unavailable(String, i32),
    Memory,
    Processor,
    Turn,
    Subagents,
    /// A server update waiting for idle goes before the next step.
    Server,
    /// The person paused this work.
    Paused,
    /// Its agent ended its turn with a background job at work.
    Jobs,
    /// A live drive goes on with its release.
    Release,
    /// Its AI key is in the closed vault, which only the owner opens.
    Vault {
        owner: bool,
    },
}

fn cli_name(provider: &str) -> &str {
    match provider {
        "codex" => "Codex",
        "claude" => "Claude",
        "opencode" => "OpenCode",
        other => other,
    }
}

impl Wait {
    /// A few words for the person waiting.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::Chat => "Waiting for this chat's turn".into(),
            Self::Update(cli) => format!("Waiting for the {} update", cli_name(cli)),
            Self::Role(role) => format!("Waiting for {role}'s current turn"),
            Self::Seat(role) => format!("Waiting for a {role} seat"),
            Self::Assigned(role, lane) => format!("Waiting for {role} {lane}"),
            Self::Unavailable(role, lane) => {
                format!("Waiting for {role} {lane} to rejoin the team")
            }
            Self::Memory => "Waiting for memory".into(),
            Self::Processor => "Waiting for the processor".into(),
            Self::Turn => "Waiting for a free turn".into(),
            Self::Subagents => "Waiting for subagent capacity".into(),
            Self::Server => "Waiting for the server update".into(),
            Self::Paused => "Paused".into(),
            Self::Jobs => "Waiting for background jobs".into(),
            Self::Release => "Waiting for its release".into(),
            Self::Vault { owner: true } => crate::vault::WAITS.into(),
            Self::Vault { owner: false } => crate::vault::MEMBER_WAITS.into(),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Admission {
    /// Runs to start now, in order, with the seat each takes.
    pub admit: Vec<(Uuid, Option<i32>)>,
    pub held: Vec<(Uuid, Wait)>,
}

/// Whether `q` may start next to `active`, and on which seat.
fn check(
    limits: &Limits,
    active: &[Running],
    available: Option<u64>,
    q: &Queued,
) -> Result<Option<i32>, Wait> {
    if active.iter().any(|r| r.conversation == q.conversation) {
        return Err(Wait::Chat);
    }
    if q.host {
        let busy = !active.is_empty();
        return ready(available, limits.pressure, limits.load, busy).map(|()| None);
    }
    if limits.updating.contains(&q.provider) {
        return Err(Wait::Update(q.provider.clone()));
    }
    let mut lane = None;
    if q.project.is_some() {
        let mine = || {
            active.iter().filter(|r| {
                r.project == q.project
                    && (q.sprint.is_none() || r.sprint.is_none() || q.sprint == r.sprint)
            })
        };

        // Roles never wait for each other: a chat has a worktree of its own,
        // and what writes in one takes the chat's one turn (above).
        if q.solo && mine().any(|r| r.role == q.role) {
            return Err(Wait::Role(q.role.clone()));
        }
        if let Some(open) = &q.seats {
            let busy: HashSet<i32> = mine()
                .filter(|r| r.role == q.role)
                .filter_map(|r| r.lane)
                .collect();
            let free = || open.iter().copied().filter(|l| !busy.contains(l));
            let preference = |lane: &i32| {
                let shared = active
                    .iter()
                    .any(|r| r.project == q.project && r.role == q.role && r.lane == Some(*lane));
                (shared, q.previous != Some(*lane), *lane)
            };
            lane = Some(match q.previous {
                Some(own) if !q.step && free().any(|l| l == own) => own,
                Some(own) if !q.step && !open.contains(&own) => {
                    return Err(Wait::Unavailable(q.role.clone(), own));
                }
                Some(own) if !q.step => return Err(Wait::Assigned(q.role.clone(), own)),
                _ => free()
                    .min_by_key(preference)
                    .ok_or_else(|| Wait::Seat(q.role.clone()))?,
            });
        }
    }
    let interactive = q.class == Class::Interactive;
    if !interactive {
        ready(available, limits.pressure, limits.load, !active.is_empty())?;
    } else if available.is_some_and(|mb| mb < INTERACTIVE_FLOOR_MB) {
        return Err(Wait::Memory);
    }
    let turns = || active.iter().filter(|r| !r.host);
    if turns().count() >= limits.turns {
        return Err(Wait::Turn);
    }
    // One slot stays free for a person's turn whenever there are two.
    let background = if limits.turns >= 2 {
        limits.turns - 1
    } else {
        1
    };
    if !interactive && turns().filter(|r| r.class != Class::Interactive).count() >= background {
        return Err(Wait::Turn);
    }
    Ok(lane)
}

#[cfg(test)]
pub(crate) fn admit(limits: &Limits, running: &[Running], queued: &[Queued]) -> Admission {
    admit_with(limits, running, queued, 0, |_| Ok(()))
}

/// Which queued runs start now and why the others wait. If a temporary
/// worker has no permit, another eligible turn can use the slot instead.
fn admit_with(
    limits: &Limits,
    running: &[Running],
    queued: &[Queued],
    now: i64,
    mut reserve: impl FnMut(Uuid) -> Result<(), Wait>,
) -> Admission {
    let mut active = running.to_vec();
    let mut available = limits.available_mb;
    let mut waiting: Vec<&Queued> = queued.iter().collect();
    let mut out = Admission::default();
    loop {
        let best = waiting
            .iter()
            .enumerate()
            .filter_map(|(i, q)| {
                check(limits, &active, available, q)
                    .ok()
                    .map(|lane| (i, lane))
            })
            .min_by_key(|(i, _)| {
                let q = waiting[*i];
                if q.queued_at <= now - FIRST_TURN_MS {
                    return (q.class, false, false, 0, q.created, q.id);
                }
                let load = active.iter().filter(|r| r.project == q.project).count();
                let has_turn = !q.host && active.iter().any(|r| !r.host && r.login == q.login);
                (q.class, true, has_turn, load, q.created, q.id)
            });
        let Some((i, lane)) = best else { break };
        let q = waiting.remove(i);
        if let Err(wait) = reserve(q.id) {
            out.held.push((q.id, wait));
            continue;
        }
        active.push(Running {
            project: q.project,
            sprint: q.sprint,
            conversation: q.conversation,
            login: q.login.clone(),
            role: q.role.clone(),
            lane,
            host: q.host,
            class: q.class,
        });
        available = available.map(|mb| mb.saturating_sub(RESERVE_MB));
        out.admit.push((q.id, lane));
    }
    for q in waiting {
        if let Err(wait) = check(limits, &active, available, q) {
            out.held.push((q.id, wait));
        }
    }
    out
}

// ---------- Running turns ----------

static RUNNING: LazyLock<Mutex<HashMap<Uuid, watch::Sender<bool>>>> = LazyLock::new(Mutex::default);

/// Routing found a model that can go on when the vault opens.
#[derive(Debug)]
pub(crate) struct VaultWait(pub(crate) crate::models::Lead);

impl std::fmt::Display for VaultWait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::vault::WAITS)
    }
}

impl std::error::Error for VaultWait {}

/// Send a late route back through the same admission check as an OpenCode row.
pub(crate) async fn park_for_vault<'e>(
    db: impl sqlx::PgExecutor<'e>,
    id: Uuid,
    lead: &crate::models::Lead,
) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "UPDATE runs r SET status='queued',provider=$2,model=$3,effort=$4,
            held=CASE WHEN c.owner_login='local' THEN $5 ELSE $6 END,
            progress=CASE WHEN c.owner_login='local' THEN $5 ELSE $6 END
         FROM runs e JOIN conversations c ON c.id=e.conversation_id
         WHERE r.id=$1 AND e.id=coalesce(r.parent_run,r.id)
           AND r.status='running' AND NOT r.cancel_requested AND NOT e.cancel_requested",
    )
    .bind(id)
    .bind(&lead.provider)
    .bind(&lead.model)
    .bind(&lead.effort)
    .bind(Wait::Vault { owner: true }.text())
    .bind(Wait::Vault { owner: false }.text())
    .execute(db)
    .await?;
    Ok(done.rows_affected() == 1)
}
static WAKE: Notify = Notify::const_new();

/// Look at the queue again soon.
pub(crate) fn wake() {
    WAKE.notify_one();
}

/// Stop a running turn now rather than at its next check of the row: a
/// cancel, or a step stopped to continue on another model. The row says which.
pub(crate) fn interrupt(run: Uuid) {
    if let Some(sender) = RUNNING.lock().expect("running turns").get(&run) {
        sender.send_replace(true);
    }
}

/// The cancel signal of a running turn.
pub(crate) fn cancelled(run: Uuid) -> Option<watch::Receiver<bool>> {
    RUNNING
        .lock()
        .expect("running turns")
        .get(&run)
        .map(watch::Sender::subscribe)
}

/// Held for reading by every model call of a CLI and for writing by that
/// CLI's update, so an update never runs under a turn of the same CLI.
pub(crate) fn cli(provider: &str) -> &'static RwLock<()> {
    static CODEX: RwLock<()> = RwLock::const_new(());
    static CLAUDE: RwLock<()> = RwLock::const_new(());
    static OTHER: RwLock<()> = RwLock::const_new(());
    match provider {
        "codex" => &CODEX,
        "claude" => &CLAUDE,
        _ => &OTHER,
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    status: String,
    created: i64,
    queued_at: i64,
    project_id: Option<Uuid>,
    sprint: Option<Uuid>,
    mode: String,
    conversation_id: Uuid,
    role: String,
    previous: Option<i32>,
    lane: Option<i32>,
    provider: String,
    login: String,
    /// A live drive whose release does not go on yet.
    release_waits: bool,
    maintenance: bool,
    class: i32,
    step: bool,
    on_hold: bool,
    on_jobs: bool,
    /// It waited for jobs and goes on while one of them still runs.
    beside_jobs: bool,
    seated: bool,
    temporary: bool,
    origin: Option<String>,
}

// A conducted envelope is never a turn: its steps are (src/conductor). A
// step prefers the seat previously assigned to that role in its own work,
// and keeps its work's place in the queue, so work already running goes on
// before work launched after it, as when it held one turn throughout. The
// units of a sprint go in the sprint's order, at the sprint's place. The
// class is the envelope's: a step of a job follow-up or a maintenance turn
// is background work, any other step is delivery, as is a turn a role or the
// server itself woke.
const SNAPSHOT: &str = "SELECT r.id,r.status,coalesce((SELECT run_ms(s.created_at)+i.position FROM runs s
            JOIN work_items i ON i.id=e.sprint_item WHERE s.id=e.sprint_run AND e.sprint_launched),
            run_ms(e.created_at)) AS created,run_ms(r.created_at) AS queued_at,c.project_id,
        CASE WHEN r.parent_run IS NOT NULL AND (e.kind='sprint' OR e.sprint_run IS NOT NULL)
            THEN coalesce(e.sprint_run,e.id) END AS sprint,
        coalesce(p.mode,'') AS mode,c.id AS conversation_id,
        CASE WHEN r.parent_run IS NULL THEN c.role ELSE coalesce(r.seat,'') END AS role,
        assignment_lane(r,e,c) AS previous,
        r.lane,r.provider,c.owner_login AS login,
        EXISTS(SELECT FROM releases v WHERE v.test_batch=r.live_drive AND v.status='waiting') AS release_waits,
        m.maintenance,
        CASE WHEN e.job_parent IS NOT NULL OR e.release_news IS NOT NULL OR m.maintenance THEN 2
             WHEN r.delivery IS NOT NULL OR r.kind IN ('sprint','step') OR r.role_message IS NOT NULL
                 OR EXISTS(SELECT FROM ops_requests q WHERE q.run_id=r.id AND q.started_by IN ('box','request')) THEN 1
             ELSE 0 END AS class,
        r.parent_run IS NOT NULL AS step,
        r.parent_run IS NOT NULL AND r.status='queued' AND work_on_hold(e) AS on_hold,
        r.parent_run IS NOT NULL AND r.status='queued' AND r.job_wake='pending' AND jobs_hold(e.id) AS on_jobs,
        r.parent_run IS NOT NULL AND r.status='queued' AND r.job_wake='pending'
            AND EXISTS(SELECT FROM background_jobs WHERE source_run=e.id AND state IN ('queued','running')) AS beside_jobs,
        ((r.parent_run IS NULL OR r.seat IS NOT NULL) AND team_size(p.mode,coalesce(r.seat,c.role))>0) AS seated,
        (e.mini_return IS NOT NULL OR (e.temporary_mini AND r.seat IS DISTINCT FROM 'PLN')) AS temporary,
        CASE WHEN e.mini_return IS NOT NULL THEN subagent_shell(e.mini_return)
             WHEN e.temporary_mini AND r.step IN ('develop','repair','review','verify','liberties')
             THEN subagent_shell(e.id) END AS origin
    FROM runs r JOIN runs e ON e.id=coalesce(r.parent_run,r.id) JOIN conversations c ON c.id=e.conversation_id
    CROSS JOIN LATERAL (SELECT EXISTS(SELECT FROM maintenance_attempts a WHERE a.run_id=e.id) AS maintenance) m
    LEFT JOIN projects p ON p.id=c.project_id
    WHERE (r.status='running' OR (r.status='queued' AND NOT r.cancel_requested
        AND (r.retry_at IS NULL OR r.retry_at<=now()))) AND NOT r.conducted
    ORDER BY e.created_at,e.id,r.created_at,r.id";

async fn owner_turns(app: &App) -> sqlx::Result<Option<i32>> {
    sqlx::query_scalar("SELECT max_turns FROM scheduler_settings")
        .fetch_one(&app.db)
        .await
}

/// Admit what may start, start it, and record why the rest waits. Whether
/// anything was queued.
async fn pass(
    app: &App,
    tasks: &mut JoinSet<()>,
    shutdown: &watch::Receiver<bool>,
) -> sqlx::Result<bool> {
    crate::commands::resume_commands(app).await?;
    // Conducted work moves on first: a finished step's successor, a resumed
    // or newly launched envelope, a step the server restarted during.
    if let Err(error) = crate::conductor::advance(app).await {
        eprintln!("Could not advance conducted work: {error:#}");
    }
    let rows = sqlx::query_as::<_, Row>(SNAPSHOT)
        .fetch_all(&app.db)
        .await?;
    // A compaction runs on its chat's session like a turn (`crate::compaction`).
    let compactions = crate::compaction::admissions(app).await?;
    if !rows.iter().any(|r| r.status == "queued")
        && !compactions.iter().any(|c| c.status == "queued")
    {
        return Ok(false);
    }
    let projects: Vec<Uuid> = rows.iter().filter_map(|r| r.project_id).collect();
    let mut open: HashMap<(Uuid, String), Vec<i32>> = HashMap::new();
    for (project, role, lane) in sqlx::query_as::<_, (Uuid, String, i32)>(
        "SELECT project_id,role,lane FROM project_seats WHERE state='open' AND project_id=ANY($1)",
    )
    .bind(&projects)
    .fetch_all(&app.db)
    .await?
    {
        open.entry((project, role)).or_default().push(lane);
    }
    let updating: Vec<String> =
        sqlx::query_scalar("SELECT provider FROM harness_updates WHERE state='running'")
            .fetch_all(&app.db)
            .await?;
    // A step of a CLI whose update is waiting does not start: the update
    // goes at the boundary between two steps.
    let updating_requested: Vec<String> =
        sqlx::query_scalar("SELECT provider FROM harness_updates WHERE state='requested'")
            .fetch_all(&app.db)
            .await?;
    let settings = settings();
    let limits = Limits {
        turns: settings.turns(owner_turns(app).await?).0,
        available_mb: available(),
        pressure: memory::pressure(),
        load: memory::load(),
        updating,
    };
    // A step requeued from inside its own turn (a usage limit with a
    // fallback, a model switch) waits until that turn has wound down, and
    // keeps its seat meanwhile.
    let winding: HashSet<Uuid> = RUNNING
        .lock()
        .expect("running turns")
        .keys()
        .copied()
        .collect();
    // An update waiting for idle gets its gap between steps: no new step
    // starts until it has gone ahead (or was cancelled).
    let server_waiting = crate::server_update::waiting(app);
    let mut server_update = server_waiting;
    let mut cli_draining = !updating_requested.is_empty();
    if server_waiting || cli_draining {
        let (jobs_busy, other_busy) = sqlx::query_as::<_, (bool, bool)>(
            "SELECT EXISTS(SELECT FROM background_jobs WHERE state IN ('queued','running'))
                  OR EXISTS(SELECT FROM acceptance_checks WHERE status IN ('queued','running')),
                EXISTS(SELECT FROM research_runs WHERE status IN ('queued','running'))
                  OR EXISTS(SELECT FROM box_leases)
                  OR EXISTS(SELECT FROM releases WHERE status='running'
                       AND NOT coalesce(step='test' AND detail LIKE 'Waiting for%test box%',false))",
        )
        .fetch_one(&app.db)
        .await?;
        // Drain model turns once the updater can use the gap.
        server_update &= !jobs_busy && !other_busy;
        cli_draining &= !jobs_busy;
    }
    let closed = crate::vault::closed().await;
    let maintenance_waits = if closed && rows.iter().any(|r| r.maintenance && r.status == "queued")
    {
        crate::github::credential::waiting(&app.db).await?
    } else {
        Vec::new()
    };
    let mut paused = Vec::new();
    let (mut running, mut queued) = (Vec::new(), Vec::new());
    let mut temporary = HashMap::new();
    for mut row in rows {
        // No model runs in a step without a seat of its own.
        let host = row.step && row.role.is_empty();
        if row.temporary {
            // Not a model turn of a numbered agent.
            row.role = "temporary".into();
            row.seated = false;
            row.previous = None;
            if let Some(shell) = row.origin {
                temporary.insert(
                    row.id,
                    subagents::Origin {
                        project: row.project_id,
                        shell,
                    },
                );
            }
        }
        if row.step && row.status == "queued" && !winding.contains(&row.id) {
            if row.on_hold {
                paused.push((row.id, Wait::Paused));
                continue;
            }
            if row.on_jobs {
                paused.push((row.id, Wait::Jobs));
                continue;
            }
            // An update waits for that job too, and only this step can end
            // it early: no gap comes from holding the step.
            if server_update && !row.beside_jobs {
                paused.push((row.id, Wait::Server));
                continue;
            }
            // No model runs in a check, so it is not in the update's way.
            if !host
                && updating_requested.contains(&row.provider)
                && ((cli_draining && !row.beside_jobs)
                    || !crate::harness_updates::ready(app, &row.provider).await)
            {
                paused.push((row.id, Wait::Update(row.provider.clone())));
                continue;
            }
        }
        if row.status == "queued" && !winding.contains(&row.id) {
            let own_token = row.maintenance
                && row
                    .project_id
                    .is_some_and(|id| maintenance_waits.contains(&id));
            if closed && (own_token || (!host && (row.provider == "opencode" || row.release_waits)))
            {
                paused.push((
                    row.id,
                    Wait::Vault {
                        owner: row.login == crate::auth::LOCAL,
                    },
                ));
                continue;
            }
            if !host && row.release_waits {
                paused.push((row.id, Wait::Release));
                continue;
            }
        }
        let class = Class::from(row.class);
        if row.status == "running" || winding.contains(&row.id) {
            running.push(Running {
                project: row.project_id,
                sprint: row.sprint,
                conversation: row.conversation_id,
                login: row.login,
                role: row.role,
                lane: row.lane,
                host,
                class,
            });
        } else {
            let seats = row.project_id.filter(|_| row.seated).map(|project| {
                open.get(&(project, row.role.clone()))
                    .cloned()
                    .unwrap_or_default()
            });
            queued.push(Queued {
                id: row.id,
                created: row.created,
                queued_at: row.queued_at,
                project: row.project_id,
                sprint: row.sprint,
                solo: !row.temporary && row.mode == "solo",
                conversation: row.conversation_id,
                login: row.login,
                role: row.role,
                seats,
                previous: row.previous,
                step: row.step,
                host,
                provider: row.provider,
                class,
            });
        }
    }
    let mut compacting = HashSet::new();
    for c in compactions {
        // The operator's own Compact and the between-turn backstop go with a
        // person's turns; an idle compaction is background work.
        let class = if c.cause == "idle" {
            Class::Upkeep
        } else {
            Class::Interactive
        };
        if c.status == "running" {
            running.push(Running {
                project: c.project_id,
                sprint: None,
                conversation: c.conversation_id,
                login: c.login,
                role: c.role,
                lane: None,
                host: false,
                class,
            });
        } else if !closed || c.provider != "opencode" {
            compacting.insert(c.id);
            queued.push(Queued {
                id: c.id,
                created: c.created,
                queued_at: c.created,
                project: c.project_id,
                sprint: None,
                solo: c.mode == "solo",
                conversation: c.conversation_id,
                login: c.login,
                role: c.role,
                seats: None,
                previous: None,
                step: false,
                host: false,
                provider: c.provider,
                class,
            });
        }
    }
    let mut permits = HashMap::new();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let mut decision = admit_with(&limits, &running, &queued, now, |id| {
        if let Some(origin) = temporary.get(&id) {
            permits.insert(id, origin.claim()?);
        }
        Ok(())
    });
    decision.held.extend(paused);
    let mut moved = Vec::new();
    for (id, lane) in decision.admit {
        if *shutdown.borrow() {
            break;
        }
        if compacting.contains(&id) {
            if crate::compaction::claim(app, id).await? {
                starting(RESERVE_MB);
                let app = app.clone();
                let stop = shutdown.clone();
                tasks.spawn(async move {
                    crate::compaction::execute(&app, id, stop).await;
                    wake();
                });
            }
            continue;
        }
        let Some(claimed) = crate::progress::claim(app, id, lane).await? else {
            continue;
        };
        moved.push(id);
        let permit = permits.remove(&id);
        if permit.is_none() {
            starting(RESERVE_MB);
        }
        let (cancel, _) = watch::channel(false);
        {
            let mut running = RUNNING.lock().expect("running turns");
            // A step answers to its envelope's id too: a cancel or a model
            // switch is sent to the sprint the operator sees.
            if let Some(parent) = claimed.parent {
                running.insert(parent, cancel.clone());
            }
            running.insert(id, cancel);
        }
        let app = app.clone();
        let stop = shutdown.clone();
        tasks.spawn(async move {
            let turn = async {
                if let Some(parent) = claimed.parent {
                    crate::conductor::turn(&app, id, parent, stop).await;
                } else {
                    crate::jobs::turn(&app, id, claimed.reviewed, claimed.notify, stop).await;
                }
            };
            if let Some(permit) = permit {
                subagents::step(&app, id, permit, turn).await;
            } else {
                turn.await;
            }
            {
                let mut running = RUNNING.lock().expect("running turns");
                running.remove(&id);
                if let Some(parent) = claimed.parent {
                    running.remove(&parent);
                }
            }
            app.changed_in(What::of(id).on(About::Queue));
            wake();
        });
    }
    let (ids, reasons): (Vec<Uuid>, Vec<String>) = decision
        .held
        .iter()
        .map(|(id, wait)| (*id, wait.text()))
        .unzip();
    moved.extend(sqlx::query_scalar::<_, Uuid>(
        "UPDATE runs r SET held=h.reason,
            progress=CASE WHEN r.progress='Queued' OR r.held IS NOT NULL THEN h.reason ELSE r.progress END
         FROM unnest($1::uuid[],$2::text[]) h(id,reason)
         WHERE r.id=h.id AND r.status='queued' AND r.held IS DISTINCT FROM h.reason
         RETURNING r.id",
    )
    .bind(&ids)
    .bind(&reasons)
    .fetch_all(&app.db)
    .await?);
    // The work shows why its next step waits: a launched or resumed
    // envelope is queued until its first step starts, like any turn.
    moved.extend(sqlx::query_scalar::<_, Uuid>(
        "UPDATE runs e SET held=CASE WHEN e.status='queued' THEN s.held ELSE e.held END,
            progress=CASE WHEN e.status='running' OR e.progress='Queued' OR e.held IS NOT NULL
                THEN s.held ELSE e.progress END
         FROM runs s
         WHERE s.id=ANY($1) AND s.parent_run=e.id AND s.status='queued' AND s.held IS NOT NULL
           AND e.status IN ('queued','running') AND NOT e.cancel_requested
           AND (e.progress IS DISTINCT FROM s.held OR (e.status='queued' AND e.held IS DISTINCT FROM s.held))
         RETURNING e.id",
    )
    .bind(&ids)
    .fetch_all(&app.db)
    .await?);
    for id in moved {
        app.changed_in(What::of(id).on(About::Queue));
    }
    Ok(true)
}

/// Admit queued turns until shutdown, then wait for the running ones to
/// record how they ended.
pub async fn worker(app: App, shutdown: watch::Receiver<bool>) {
    use About::*;
    const LEFT: &str = "SELECT EXISTS(SELECT FROM runs WHERE status IN ('queued','running'))";
    crate::resume::reconnect(&app, LEFT).await;
    let hears = [Work, Queue, Settings, Machines, Releases, Research, Server];
    let (mut tasks, _) = run_loop(
        &app,
        shutdown,
        On {
            name: "The queue of turns",
            hears: &hears,
            wake: Some(&WAKE),
        },
        (JoinSet::new(), None::<Instant>),
        |app, stop, (tasks, minute)| {
            Box::pin(async move {
                // Paused steps whose usage limit has reset go back in the queue.
                let mut wait = match crate::delivery::limits::wake(app).await {
                    Ok(next) => next,
                    Err(error) => {
                        eprintln!("Could not resume work after a usage limit reset: {error}");
                        LOOK
                    }
                };
                // Chats that went quiet count minutes.
                let a_minute = crate::loops::minute();
                let quiet = minute.is_none_or(|at: Instant| at.elapsed() >= a_minute);
                if quiet {
                    *minute = Some(Instant::now());
                }
                wait = wait.min(a_minute);
                // The hidden turns that write where a chat stopped, for the next one.
                match crate::position::pass(app, tasks, stop, quiet).await {
                    Ok(true) => wait = wait.min(LOOK),
                    Ok(false) => {}
                    Err(error) => eprintln!("Could not close out chats: {error}"),
                }
                // Compactions the host makes on its own: the backstop and idle chats.
                if let Err(error) = crate::compaction::sweep(app, quiet).await {
                    eprintln!("Could not check chats for compaction: {error}");
                }
                let retry = sqlx::query_scalar::<_, Option<f64>>(
                    "SELECT extract(epoch FROM min(retry_at)-now())::float8 FROM runs
                     WHERE status='queued' AND NOT cancel_requested AND retry_at>now()",
                )
                .fetch_one(&app.db)
                .await?;
                wait = wait.min(crate::loops::until(retry, Duration::ZERO));
                // Memory moves on its own, so what waits is looked at again.
                if pass(app, tasks, stop).await? {
                    wait = wait.min(LOOK);
                }
                while tasks.try_join_next().is_some() {}
                Ok(wait)
            })
        },
    )
    .await;
    while tasks.join_next().await.is_some() {}
}

/// Integration checks, one at a time, beside the turns.
pub async fn checks(app: App, shutdown: watch::Receiver<bool>) {
    let hears = [About::Work, About::Machines];
    run_loop(
        &app,
        shutdown,
        On {
            name: "Integration checks",
            hears: &hears,
            wake: None,
        },
        (),
        |app, stop, ()| Box::pin(async move { crate::acceptance::next(app, stop.clone()).await }),
    )
    .await;
}

/// CLI updates, each when no turn of that CLI is queued or running.
pub async fn updates(app: App, shutdown: watch::Receiver<bool>) {
    let hears = [About::Work, About::Queue, About::Server];
    let replaced = Notify::const_new();
    let work = run_loop(
        &app,
        shutdown,
        On {
            name: "CLI updates",
            hears: &hears,
            wake: Some(&replaced),
        },
        (),
        |app, stop, ()| {
            Box::pin(async move {
                let wait = crate::harness_updates::idle(app, stop).await?;
                if wait == AGAIN {
                    wake();
                }
                Ok(wait)
            })
        },
    );
    // Claude Code replaces itself in the background.
    let watch = async {
        let mut known = None;
        loop {
            let now = crate::harness_updates::installed(&app, "claude");
            if known.as_ref() != Some(&now) {
                known = Some(now);
                replaced.notify_one();
            }
            tokio::time::sleep(LOOK).await;
        }
    };
    tokio::select! {
        () = work => {}
        () = watch => {}
    }
}

// ---------- What the owner sees ----------

pub fn routes() -> Router<App> {
    Router::new().route("/api/server/turns", get(show).post(set))
}

/// The last 30 days: turns that ran, the ones that stalled and how that
/// ended, and the ones whose harness or server died under them. The steps of
/// one piece of work count as one turn.
const HEALTH: &str = "SELECT count(*),count(*) FILTER (WHERE stalled),
        count(*) FILTER (WHERE stalled AND NOT stuck),count(*) FILTER (WHERE stuck AND cancelled),
        count(*) FILTER (WHERE died)
    FROM (SELECT coalesce(bool_or(quiet='stalled'),false) AS stalled,
            coalesce(bool_or(quiet='stalled' AND NOT went_on),false) AS stuck,
            bool_or(status='cancelled') AS cancelled,bool_or(died OR crashes>0) AS died
        FROM runs WHERE created_at>now()-interval '30 days' AND started_at IS NOT NULL
        GROUP BY coalesce(parent_run,id)) r";

async fn snapshot(app: &App) -> Api {
    let settings = settings();
    let owner = owner_turns(app).await?;
    let (turns, source) = settings.turns(owner);
    let (running, queued, held): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE status='running'),count(*) FILTER (WHERE status='queued'),
            count(*) FILTER (WHERE status='queued' AND held IS NOT NULL)
         FROM runs WHERE status IN ('queued','running') AND NOT conducted",
    )
    .fetch_one(&app.db)
    .await?;
    let (turns_run, stalled, went_on, cancelled, died): (i64, i64, i64, i64, i64) =
        sqlx::query_as(HEALTH).fetch_one(&app.db).await?;
    let available = memory::available_mb();
    Ok(Json(json!({
        "recent": {"turns": turns_run, "stalled": stalled, "went_on": went_on,
            "cancelled": cancelled, "died": died},
        "turns": turns,
        "source": source,
        "auto": auto_turns(settings.total_mb, memory::cores()),
        "choice": owner,
        "choices": CHOICES,
        "checks": settings.checks,
        "jobs": settings.jobs,
        "memory": {
            "total_mb": settings.total_mb,
            "available_mb": available,
            "floor_mb": FLOOR_MB,
            "low": available.is_some_and(|mb| mb < FLOOR_MB),
        },
        "running": running,
        "queued": queued,
        "held": held,
    })))
}

async fn show(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    snapshot(&app).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    turns: Option<usize>,
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(choice): Json<Choice>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    if choice.turns.is_some_and(|n| !CHOICES.contains(&n)) {
        return Err(bad("Choose Auto or one of the listed caps."));
    }
    sqlx::query("UPDATE scheduler_settings SET max_turns=$1")
        .bind(choice.turns.map(|n| n as i32))
        .execute(&app.db)
        .await?;
    wake();
    app.private_changed_in(LOCAL, What::about(About::Server));
    snapshot(&app).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(turns: usize) -> Limits {
        Limits {
            turns,
            available_mb: Some(8192),
            pressure: None,
            load: None,
            updating: Vec::new(),
        }
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn queued(n: u128, project: u128, role: &str, class: Class) -> Queued {
        Queued {
            id: id(n),
            created: n as i64,
            queued_at: n as i64,
            project: Some(id(1000 + project)),
            sprint: None,
            solo: false,
            conversation: id(2000 + n),
            login: "one@example.test".into(),
            role: role.into(),
            seats: (role != "ADM").then(|| vec![1, 2]),
            previous: None,
            step: false,
            host: false,
            provider: if n.is_multiple_of(2) {
                "codex"
            } else {
                "claude"
            }
            .into(),
            class,
        }
    }

    fn running(q: &Queued, lane: Option<i32>) -> Running {
        Running {
            project: q.project,
            sprint: q.sprint,
            conversation: q.conversation,
            login: q.login.clone(),
            role: q.role.clone(),
            lane,
            host: q.host,
            class: q.class,
        }
    }

    #[test]
    fn first_turn_gets_a_free_slot_in_the_same_project() {
        let current = queued(1, 1, "ADM", Class::Interactive);
        let waiting = queued(2, 1, "ADM", Class::Interactive);
        let first = Queued {
            login: "two@example.test".into(),
            ..queued(3, 1, "ADM", Class::Interactive)
        };
        let background = Queued {
            login: "three@example.test".into(),
            ..queued(4, 1, "ADM", Class::Upkeep)
        };
        let result = admit(
            &limits(3),
            &[running(&current, None)],
            &[waiting, first, background],
        );
        assert_eq!(result.admit, vec![(id(3), None), (id(2), None)]);
    }

    #[test]
    fn a_fresh_step_of_an_old_sprint_shares_turns_until_it_ages() {
        let current = queued(1, 1, "ADM", Class::Steps);
        let waiting = Queued {
            queued_at: FIRST_TURN_MS,
            sprint: Some(id(10)),
            step: true,
            ..queued(2, 1, "ADM", Class::Steps)
        };
        let first = Queued {
            queued_at: waiting.queued_at + 1,
            login: "two@example.test".into(),
            ..queued(3, 2, "ADM", Class::Steps)
        };
        let active = [running(&current, None)];
        let turns = [waiting, first];
        let now = turns[0].queued_at + FIRST_TURN_MS;
        let before = admit_with(&limits(3), &active, &turns, now - 1, |_| Ok(()));
        assert_eq!(before.admit, vec![(id(3), None)]);
        let after = admit_with(&limits(3), &active, &turns, now, |_| Ok(()));
        assert_eq!(after.admit, vec![(id(2), None)]);
    }

    #[test]
    fn caps_from_the_host() {
        // A 16 GB machine, which reports a little less, with four processors.
        for mb in [16 * 1024, 15388] {
            assert_eq!(auto_turns(Some(mb), 4), 4);
            assert_eq!((auto_checks(Some(mb), 4), auto_jobs(Some(mb), 4)), (1, 1));
        }
        assert_eq!(auto_sub_agents(Some(8 * 1024), 4), 1);
        assert_eq!(auto_sub_agents(Some(16 * 1024), 4), 8);
        assert_eq!(auto_sub_agents(Some(128 * 1024), 32), 64);
        assert_eq!(auto_turns(Some(8 * 1024), 4), 1);
        assert_eq!(auto_turns(None, 4), 2);
        // Many small processors do not raise a small machine; few hold a big one.
        assert_eq!(auto_turns(Some(16 * 1024), 64), 4);
        assert_eq!(auto_turns(Some(128 * 1024), 4), 8);
        assert_eq!(auto_turns(Some(64 * 1024), 16), 28);
        assert_eq!(auto_turns(Some(256 * 1024), 64), 32);
        assert_eq!(
            (
                auto_checks(Some(32 * 1024), 8),
                auto_jobs(Some(32 * 1024), 8)
            ),
            (2, 2)
        );
        assert_eq!(
            (
                auto_checks(Some(128 * 1024), 32),
                auto_jobs(Some(128 * 1024), 32)
            ),
            (8, 8)
        );
    }

    #[test]
    fn live_readings_hold_background_work() {
        assert_eq!(ready(Some(8192), None, None, true), Ok(()));
        assert_eq!(ready(Some(1500), None, None, false), Err(Wait::Memory));
        assert_eq!(
            ready(Some(8192), Some(40.0), None, false),
            Err(Wait::Memory)
        );
        assert_eq!(
            ready(Some(8192), None, Some(2.0), true),
            Err(Wait::Processor)
        );
        // A host others keep busy still runs one.
        assert_eq!(ready(Some(8192), None, Some(2.0), false), Ok(()));
        // What just started counts until it shows in the readings.
        let now = Instant::now();
        let mut recent = vec![(now - SETTLING, 512), (now, 512), (now, 2048)];
        assert_eq!(settling(&mut recent, now), 2560);
        assert_eq!(recent.len(), 2);
    }

    #[test]
    fn people_first_then_the_quieter_project_then_the_oldest() {
        let a = queued(1, 1, "DEV", Class::Steps);
        let b = queued(2, 1, "DEV", Class::Steps);
        let c = queued(3, 2, "DEV", Class::Steps);
        let ask = queued(9, 3, "ADM", Class::Interactive);
        let out = admit(
            &limits(4),
            &[],
            &[a.clone(), b.clone(), c.clone(), ask.clone()],
        );
        // The Ask goes first, then a, then project 2 (no turns yet) before project 1's second.
        assert_eq!(
            out.admit.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![ask.id, a.id, c.id, b.id]
        );
        assert_eq!(out.admit[0].1, None);
        assert_eq!((out.admit[1].1, out.admit[3].1), (Some(1), Some(2)));
        assert_eq!(out.held, Vec::new());
    }

    #[test]
    fn one_slot_stays_free_for_a_person() {
        let steps: Vec<_> = (1..=4).map(|n| queued(n, n, "DEV", Class::Steps)).collect();
        let out = admit(&limits(4), &[], &steps);
        assert_eq!(out.admit.len(), 3);
        assert_eq!(out.held, vec![(steps[3].id, Wait::Turn)]);
        let busy: Vec<_> = steps[..3].iter().map(|q| running(q, Some(1))).collect();
        let ask = queued(10, 9, "DEV", Class::Interactive);
        let out = admit(&limits(4), &busy, &[steps[3].clone(), ask.clone()]);
        assert_eq!(out.admit, vec![(ask.id, Some(1))]);
        assert_eq!(out.held, vec![(steps[3].id, Wait::Turn)]);
        // With a cap of one, background work still runs.
        assert_eq!(admit(&limits(1), &[], &steps[..1]).admit.len(), 1);
    }

    #[test]
    fn assignments_wait_for_their_exact_open_seat() {
        let mut first = queued(1, 1, "DEV", Class::Interactive);
        first.previous = Some(2);
        let out = admit(&limits(4), &[], &[first.clone()]);
        assert_eq!(out.admit, vec![(first.id, Some(2))]);
        // A different chat occupies DEV 2. A turn in this chat waits on the chat itself.
        let mut second = queued(2, 1, "DEV", Class::Interactive);
        let occupied = [running(&second, Some(2))];
        let blocked = admit(&limits(4), &occupied, std::slice::from_ref(&first));
        assert_eq!(
            blocked.held,
            vec![(first.id, Wait::Assigned("DEV".into(), 2))]
        );
        first.seats = Some(vec![1]);
        let closed = admit(&limits(4), &[], std::slice::from_ref(&first));
        assert_eq!(
            closed.held,
            vec![(first.id, Wait::Unavailable("DEV".into(), 2))]
        );
        // DEV 2 is draining: only DEV 1 is open, and it is busy.
        second.seats = Some(vec![1]);
        let out = admit(&limits(4), &[running(&first, Some(1))], &[second.clone()]);
        assert_eq!(out.held, vec![(second.id, Wait::Seat("DEV".into()))]);
        assert_eq!(Wait::Seat("DEV".into()).text(), "Waiting for a DEV seat");
        // No open seat at all.
        second.seats = Some(Vec::new());
        assert_eq!(admit(&limits(4), &[], &[second.clone()]).held.len(), 1);
    }

    #[test]
    fn a_step_takes_its_agent_when_free_and_any_other_when_not() {
        let mut repair = queued(1, 1, "DEV", Class::Steps);
        (repair.step, repair.previous) = (true, Some(2));
        let one = std::slice::from_ref(&repair);
        assert_eq!(
            admit(&limits(8), &[], one).admit,
            vec![(repair.id, Some(2))]
        );
        let two = running(&queued(2, 1, "DEV", Class::Steps), Some(2));
        let taken = admit(&limits(8), std::slice::from_ref(&two), one);
        assert_eq!(taken.admit, vec![(repair.id, Some(1))]);
        // It waits only when none is free, then for any of them.
        let first = running(&queued(3, 1, "DEV", Class::Steps), Some(1));
        let full = admit(&limits(8), &[first, two], one);
        assert_eq!(full.held, vec![(repair.id, Wait::Seat("DEV".into()))]);
        // Its agent left the team.
        repair.seats = Some(vec![1]);
        let left = admit(&limits(8), &[], std::slice::from_ref(&repair));
        assert_eq!(left.admit, vec![(repair.id, Some(1))]);
    }

    #[test]
    fn independent_sprints_share_a_seat_only_when_necessary() {
        let first = Queued {
            sprint: Some(id(101)),
            step: true,
            ..queued(1, 1, "REV", Class::Steps)
        };
        let mut second = Queued {
            sprint: Some(id(102)),
            step: true,
            previous: Some(1),
            ..queued(2, 1, "REV", Class::Steps)
        };
        let active = [running(&first, Some(1))];
        assert_eq!(
            admit(&limits(4), &active, std::slice::from_ref(&second)).admit,
            vec![(second.id, Some(2))]
        );
        second.seats = Some(vec![1]);
        assert_eq!(
            admit(&limits(4), &active, std::slice::from_ref(&second)).admit,
            vec![(second.id, Some(1))]
        );
        second.sprint = first.sprint;
        assert_eq!(
            admit(&limits(4), &active, std::slice::from_ref(&second)).held,
            vec![(second.id, Wait::Seat("REV".into()))]
        );
    }

    #[test]
    fn a_host_check_waits_for_memory_and_processors_only() {
        let check = |n| Queued {
            seats: None,
            solo: true,
            step: true,
            host: true,
            ..queued(n, 1, "", Class::Steps)
        };
        // The one turn is taken and its CLI is being updated. Two checks of
        // a Solo project start beside it.
        let mut tight = limits(1);
        tight.updating = vec!["codex".into(), "claude".into()];
        let turn = running(&queued(9, 1, "DEV", Class::Interactive), Some(1));
        let checks = [check(1), check(2)];
        let out = admit(&tight, std::slice::from_ref(&turn), &checks);
        assert_eq!(out.admit, vec![(checks[0].id, None), (checks[1].id, None)]);
        // They leave the turns and the seats to the agents.
        let busy = checks.each_ref().map(|q| running(q, None));
        let build = queued(3, 1, "DEV", Class::Steps);
        let out = admit(&limits(2), &busy, std::slice::from_ref(&build));
        assert_eq!(out.admit, vec![(build.id, Some(1))]);
        let mut low = limits(8);
        low.available_mb = Some(1500);
        assert_eq!(
            admit(&low, &[], &checks[..1]).held,
            vec![(checks[0].id, Wait::Memory)]
        );
        let mut loaded = limits(8);
        loaded.load = Some(3.0);
        assert_eq!(
            admit(&loaded, &[turn], &checks[..1]).held,
            vec![(checks[0].id, Wait::Processor)]
        );
    }

    #[test]
    fn solo_runs_one_turn_per_role() {
        let solo = |n, role| Queued {
            solo: true,
            seats: (role != "ADM").then(|| vec![1]),
            ..queued(n, 1, role, Class::Interactive)
        };
        let first = solo(1, "DEV");
        let mut step = solo(2, "REV");
        // A review step of DEV's chat never runs beside that chat's own turn.
        step.conversation = first.conversation;
        let rest = [
            solo(3, "PLN"),
            solo(4, "ADM"),
            solo(5, "ADM"),
            solo(6, "DEV"),
        ];
        let out = admit(
            &limits(8),
            &[running(&first, Some(1))],
            &[std::slice::from_ref(&step), &rest].concat(),
        );
        let started: Vec<_> = out.admit.iter().map(|(id, _)| *id).collect();
        assert_eq!(started, vec![rest[0].id, rest[1].id]);
        assert_eq!(
            out.held,
            vec![
                (step.id, Wait::Chat),
                (rest[2].id, Wait::Role("ADM".into())),
                (rest[3].id, Wait::Role("DEV".into())),
            ]
        );
    }

    #[test]
    fn one_cli_memory_processors_and_updates() {
        let a = queued(2, 1, "DEV", Class::Interactive);
        let b = queued(4, 2, "DEV", Class::Interactive);
        let c = queued(6, 3, "DEV", Class::Interactive);
        let d = queued(7, 4, "DEV", Class::Interactive);
        // One CLI may take every turn: the usage reserve protects its account.
        let out = admit(&limits(8), &[], &[a.clone(), b, c, d.clone()]);
        assert_eq!((out.admit.len(), out.held.len()), (4, 0));
        let mut low = limits(8);
        low.available_mb = Some(1500);
        let steps = queued(8, 5, "DEV", Class::Steps);
        let out = admit(&low, &[], &[steps.clone(), a.clone()]);
        assert_eq!(out.admit, vec![(a.id, Some(1))]);
        assert_eq!(out.held, vec![(steps.id, Wait::Memory)]);
        low.available_mb = Some(900);
        assert_eq!(
            admit(&low, &[], std::slice::from_ref(&a)).held,
            vec![(a.id, Wait::Memory)]
        );
        let mut pressed = limits(8);
        pressed.pressure = Some(40.0);
        let out = admit(&pressed, &[], &[steps.clone(), a.clone()]);
        assert_eq!(out.admit.len(), 1);
        let mut loaded = limits(8);
        loaded.load = Some(3.0);
        let out = admit(&loaded, &[], &[steps.clone(), a.clone()]);
        assert_eq!(out.admit, vec![(a.id, Some(1))]);
        assert_eq!(out.held, vec![(steps.id, Wait::Processor)]);
        let mut updating = limits(8);
        updating.updating = vec!["codex".into()];
        let out = admit(&updating, &[], &[a.clone(), d.clone()]);
        assert_eq!(out.admit, vec![(d.id, Some(1))]);
        assert_eq!(out.held, vec![(a.id, Wait::Update("codex".into()))]);
    }

    #[test]
    fn one_turn_per_chat() {
        let a = queued(1, 1, "DEV", Class::Interactive);
        let out = admit(
            &limits(4),
            &[running(&a, Some(1))],
            std::slice::from_ref(&a),
        );
        assert_eq!(out.held, vec![(a.id, Wait::Chat)]);
    }
}
