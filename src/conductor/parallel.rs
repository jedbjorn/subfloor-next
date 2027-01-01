//! Units of a sprint at the same time. The sprint's own run waits here
//! between its plan and its conclusion while each unit that builds runs as
//! reviewed work of its own (`crate::delivery::parallel`): its own chat and
//! seat, worktree, checks, review rounds, repairs and pauses. What holds one
//! unit up never holds up another that does not need it.
//!
//! Mechanics only, read from the record each time: a unit is ready once the
//! units it requires are on the sprint's branch, and starts from there
//! (`landing`). The rest of this file is a sprint from before that branch,
//! which ends as it began: a pull request per unit, and a unit is ready once
//! the ones it requires are merged; it starts from the default branch as
//! GitHub has it then. The host fetches that; if it cannot, the start waits and is
//! tried again. Nothing here merges or allows a merge: `github::merge` does,
//! on the person's word. The sprint only says which merge it waits for. When
//! the default branch moves, approved units that are still open are brought
//! up to date with it first (`crate::delivery::sync`).
//!
//! Locks: the sprint's row, then its units' rows.
use super::{Attempt, landing};
use crate::{
    App,
    changes::{About, What},
    delivery::sync::Follow,
    delivery::{Plan, manage},
    github::{broker::Repository, sync, watch as pulls},
    runner,
    standstill::{self, HOST_FAILURE, STOPPED_UNIT},
};
use anyhow::{Context, Result, ensure};
use sqlx::{Postgres, Transaction, types::Json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::{Notify, broadcast::error::RecvError, watch};
use uuid::Uuid;

/// Seconds before a start GitHub held up is tried again, and between looks
/// when nothing says a unit moved.
const RETRY: f64 = 30.0;
/// Seconds between looks at the default branch for commits from outside this
/// server, and before one that GitHub's word on a pull request asks for.
const OUTSIDE: f64 = 600.0;
const TOLD: f64 = 60.0;

static WAKE: Notify = Notify::const_new();
/// Sprints being looked after now, and whether to look again after.
static BUSY: LazyLock<Mutex<HashMap<Uuid, bool>>> = LazyLock::new(Mutex::default);

/// A unit, its pull request or a merge moved.
pub(crate) fn wake() {
    WAKE.notify_one();
}

pub(crate) async fn worker(app: App, mut stop: watch::Receiver<bool>) {
    let mut changes = pulls::subscribe();
    loop {
        match sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM runs WHERE kind='sprint' AND status IN ('running','blocked')
               AND delivery->>'parallel'='true' AND NOT cancel_requested
               AND (status='running' OR resume_at IS NOT NULL) ORDER BY created_at",
        )
        .fetch_all(&app.db)
        .await
        {
            Ok(open) => {
                for id in open {
                    look_after(&app, id);
                }
            }
            Err(error) => eprintln!("Sprint units paused: {error}"),
        }
        if let Err(error) = super::merging::look(&app).await {
            eprintln!("Merges of finished work paused: {error:#}");
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs_f64(pulls::secs(RETRY).max(0.1))) => {}
            _ = WAKE.notified() => {}
            change = changes.recv() => if matches!(change, Err(RecvError::Closed)) {
                changes = pulls::subscribe();
            },
            _ = stop.changed() => return,
        }
        if *stop.borrow() {
            return;
        }
    }
}

/// One look at a time per sprint, each beside the others.
fn look_after(app: &App, id: Uuid) {
    if let Some(again) = BUSY.lock().expect("sprints").get_mut(&id) {
        *again = true;
        return;
    }
    BUSY.lock().expect("sprints").insert(id, false);
    let app = app.clone();
    tokio::spawn(async move {
        if let Err(error) = tend(&app, id).await {
            eprintln!("Could not move the units of sprint {id} on: {error:#}");
        }
        if BUSY.lock().expect("sprints").remove(&id) == Some(true) {
            wake();
        }
    });
}

#[derive(sqlx::FromRow)]
struct Line {
    id: i64,
    unit: i32,
    kind: String,
    requires: Vec<i32>,
    state: String,
    waits: Option<String>,
    ended_ms: Option<i64>,
    run: Option<Uuid>,
    status: Option<String>,
    reason: Option<String>,
    asks: bool,
    paused: bool,
    empty: bool,
    number: Option<i32>,
    pull: Option<String>,
    merge_wait: Option<String>,
    granted: bool,
    merged: bool,
    merge_sha: Option<String>,
    note: Option<String>,
    look: bool,
    apart: bool,
    on_hold: bool,
    stepping: bool,
    /// It lands on the sprint's branch, and where it did.
    local: bool,
    landed: Option<String>,
    /// The person went on without it.
    skipped: bool,
}

const LINES: &str =
    "SELECT w.id,w.unit,w.kind,w.requires,w.state,w.waits,w.ended_ms,r.id AS run,r.status,
        coalesce(CASE WHEN r.delivery->>'stage' IN ('blocked','failed','stalled','changes_requested')
            THEN objections(r.delivery#>'{rounds,-1}') END,nullif(trim(r.progress),'')) AS reason,
        coalesce(r.status='blocked' AND (r.question IS NOT NULL OR r.delivery->>'stage'='escalated'),false) AS asks,
        coalesce(r.status='blocked' AND r.delivery->>'stage'='limited',false) AS paused,
        coalesce(r.status='verified' AND r.diff='',false) AS empty,
        p.number,p.state AS pull,p.merge_wait,
        EXISTS(SELECT FROM merge_word(p)) AS granted,
        coalesce(p.state='merged' OR m.state='merged',false) AS merged,
        CASE WHEN m.state='merged' AND m.merge_sha<>m.head_sha THEN m.merge_sha END AS merge_sha,d.note,
        coalesce(r.status='verified' AND r.diff<>'' AND p.state='open' AND m.id IS NULL
            AND p.approved_tree=p.pushed_tree AND (base_moved(w) OR w.seen_at<now()-$2*interval '1 second'
                OR (p.mergeable_state IN ('dirty','behind') AND w.seen_at<now()-$3*interval '1 second')),false) AS look,
        coalesce(p.mergeable_state='behind',false) AS apart,w.on_hold,w.landed,w.skipped,
        coalesce(r.delivery#>>'{part,local}'='true',false) AS local,
        EXISTS(SELECT FROM runs s WHERE s.parent_run=r.id AND s.status='running') AS stepping
     FROM work_items w LEFT JOIN runs r ON r.id=w.unit_run LEFT JOIN pull_requests p ON p.run_id=r.id
     LEFT JOIN merges m ON m.pull_request=p.id LEFT JOIN draft_pulls d ON d.run_id=r.id
     WHERE w.run_id=$1 ORDER BY w.position";

/// Where a unit stands: its row's state and what it waits for.
struct Standing {
    state: &'static str,
    waits: Option<String>,
    /// What it asks of the person, for the sprint's own line.
    yours: Option<String>,
}

impl Line {
    fn builds(&self) -> bool {
        self.kind == "build"
    }

    /// Approved, with a pull request only the person can let through.
    fn your_merge(&self) -> Option<i32> {
        self.number.filter(|_| {
            self.status.as_deref() == Some("verified")
                && self.pull.as_deref() == Some("open")
                && !self.granted
                && !self.merged
        })
    }

    fn standing(&self, all: &[Line]) -> Standing {
        let at = |state, waits: Option<String>| Standing {
            state,
            waits,
            yours: None,
        };
        let yours = |state, waits: String, yours: String| Standing {
            state,
            waits: Some(waits),
            yours: Some(yours),
        };
        let unit = self.unit;
        if self.skipped {
            return at("done", Some("Left out".into()));
        }
        // A start or join can stop without changing a unit run: it
        // either doesn't exist yet or still holds its genuine approval.
        if self.state == "stopped"
            && (self.run.is_none() || self.local && self.status.as_deref() == Some("verified"))
            && self.landed.is_none()
        {
            return yours(
                "stopped",
                self.waits
                    .clone()
                    .unwrap_or_else(|| "Could not move this unit on.".into()),
                format!("Unit {unit} stopped"),
            );
        }
        let Some(status) = self.status.as_deref() else {
            return match self.state.as_str() {
                "active" => at("active", None),
                "done" => at("done", None),
                _ if self.on_hold => at("pending", Some("Paused".into())),
                _ => at("pending", self.after(all)),
            };
        };
        match status {
            "queued" | "running" if self.on_hold => at(
                "active",
                Some(if self.stepping {
                    "Pauses after this step".into()
                } else {
                    "Paused".into()
                }),
            ),
            "queued" | "running" => at("active", None),
            _ if self.paused => at("active", Some("Paused at a usage limit".into())),
            _ if self.asks => yours(
                "active",
                "Waits for your answer".into(),
                format!("Unit {unit} waits for your answer"),
            ),
            "verified" if self.merged || self.empty || self.landed.is_some() => at("done", None),
            "verified" if self.local => at("active", Some("Joining the sprint branch".into())),
            "verified" => match (self.number, self.pull.as_deref()) {
                (None, _) => at(
                    "active",
                    Some(
                        self.note
                            .clone()
                            .unwrap_or("Opening its pull request".into()),
                    ),
                ),
                (Some(number), Some("closed")) => yours(
                    "stopped",
                    format!("#{number} was closed"),
                    format!("#{number} of unit {unit} was closed"),
                ),
                (Some(number), _) if self.granted => at(
                    "active",
                    Some(format!("#{number} {}", merging(self.merge_wait.as_deref()))),
                ),
                (Some(number), _) => yours(
                    "active",
                    format!("Waits for you to merge #{number}"),
                    format!("Merge #{number}{}", self.unblocks(all)),
                ),
            },
            "cancelled" => yours(
                "stopped",
                self.reason.clone().unwrap_or_else(|| "Cancelled".into()),
                format!("Unit {unit} was cancelled"),
            ),
            _ => yours(
                "stopped",
                self.reason
                    .clone()
                    .unwrap_or_else(|| "Stopped. Go on in its chat.".into()),
                format!("Unit {unit} stopped"),
            ),
        }
    }

    fn unmet<'a>(&self, all: &'a [Line]) -> Vec<&'a Line> {
        all.iter()
            .filter(|l| self.requires.contains(&l.unit) && l.state != "done")
            .collect()
    }

    /// What a unit that has not started starts after.
    fn after(&self, all: &[Line]) -> Option<String> {
        let unmet = self.unmet(all);
        if let Some(number) = unmet.iter().find_map(|l| l.your_merge()) {
            return Some(format!("Starts when you merge #{number}"));
        }
        let names: Vec<_> = unmet.iter().map(|l| l.unit.to_string()).collect();
        match names.as_slice() {
            [] => None,
            [one] => Some(format!("Starts after unit {one}")),
            [first @ .., last] => Some(format!(
                "Starts after units {} and {last}",
                first.join(", ")
            )),
        }
    }

    /// The units that wait for this merge alone.
    fn unblocks(&self, all: &[Line]) -> String {
        let next: Vec<_> = all
            .iter()
            .filter(|l| l.run.is_none() && l.state != "done")
            .filter(|l| matches!(l.unmet(all).as_slice(), [only] if only.unit == self.unit))
            .map(|l| l.unit.to_string())
            .collect();
        match next.as_slice() {
            [] => String::new(),
            [one] => format!(" to start unit {one}"),
            many => format!(" to start units {}", many.join(", ")),
        }
    }
}

/// What a pull request the person already allowed to merge waits on.
pub(super) fn merging(wait: Option<&str>) -> &'static str {
    match wait {
        Some("checks_running") => "merges when its checks pass",
        Some("checks_failed") => "waits: checks failed",
        Some("approval" | "blocked") => "waits for approval on GitHub",
        Some("conflicted") => "conflicts with the default branch",
        Some("behind") => "is behind the default branch",
        Some("rule" | "refused") => "waits: GitHub refused the merge",
        Some("head_moved" | "approval_changed") => "waits: it changed since the review",
        Some("binding" | "authority") => "waits: the merge permission ended",
        _ => "is merging",
    }
}

/// Why a merge that was allowed needs the person's own click after all.
pub(super) fn yours(wait: &str) -> Option<&'static str> {
    match wait {
        "overlaps" => Some("the default branch changed the same files since the review"),
        "answered" => Some("your answer came after the review"),
        _ => None,
    }
}

/// The sprint's own line while it waits: how far it is, then what it asks.
fn summary(lines: &[Line], standings: &[Standing], branch: bool) -> String {
    let out = lines.iter().filter(|l| l.skipped).count();
    let done = standings.iter().filter(|s| s.state == "done").count() - out;
    let word = if branch { "landed" } else { "done" };
    let mut text = format!("{done} of {} units {word}", lines.len());
    if out > 0 {
        text += &format!(" · {out} left out");
    }
    // A merge that starts another unit first.
    let asks: Vec<_> = standings.iter().filter_map(|s| s.yours.as_ref()).collect();
    if let Some(ask) = asks
        .iter()
        .find(|a| a.contains(" to start unit"))
        .or(asks.first())
    {
        text += &format!(" · {ask}");
    }
    text
}

/// What there is to do for a sprint after its rows are up to date.
#[derive(Default)]
pub(super) struct Due {
    /// Units that can start now, in PLN's order.
    pub(super) start: Vec<i32>,
    /// A report is ready, and whether it builds on merged units.
    pub(super) report: Option<bool>,
    pub(super) conclude: bool,
    /// No unit was launched yet.
    first: bool,
    /// Merge commits the default branch must hold before anything starts.
    merges: Vec<String>,
    /// Approved units to compare with the default branch: the run, its row,
    /// and whether to sync it also when nothing overlaps.
    looks: Vec<(Uuid, i64, bool)>,
    /// The sprint has a branch of its own: `landing` moves it on.
    branch: bool,
    /// Approved units to put on it.
    pub(super) land: Vec<landing::Unit>,
}

/// Bring the units' rows up to date and say what is due. None when the
/// sprint is no longer waiting for units.
async fn follow(app: &App, id: Uuid) -> Result<Option<Due>> {
    let mut tx = app.db.begin().await?;
    let Some((plan, owner, status, stepping)) = open(&mut tx, id).await? else {
        return Ok(None);
    };
    let on_hold: bool = sqlx::query_scalar("SELECT on_hold FROM runs WHERE id=$1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if plan.next() == Some(crate::delivery::Next::Conclude) {
        // Merged and moved already: only the step is missing.
        tx.commit().await?;
        super::advance_one(app, id).await?;
        return Ok(None);
    }
    let mut lines = lines(&mut tx, id).await?;
    if lines.is_empty() {
        return Ok(None);
    }
    // States first, so that what a unit waits for is read from new ones.
    let states: Vec<_> = lines.iter().map(|l| l.standing(&lines).state).collect();
    let before: Vec<_> = lines.iter().map(|l| l.state.clone()).collect();
    for (line, state) in lines.iter_mut().zip(&states) {
        line.state = (*state).into();
    }
    let standings: Vec<_> = lines.iter().map(|l| l.standing(&lines)).collect();
    let branch = plan.one_branch();
    let mut changed = false;
    for ((line, now), before) in lines.iter_mut().zip(&standings).zip(&before) {
        let waits = now.waits.as_deref().map(|w| {
            let short: String = w.chars().take(240).collect();
            short
        });
        if now.state == before && waits == line.waits {
            continue;
        }
        changed = true;
        // A unit's own account and trees come from its run once it has any.
        line.ended_ms = sqlx::query_scalar(
            "UPDATE work_items w SET state=$2,waits=$3,
                round=coalesce(jsonb_array_length(r.delivery->'rounds'),w.round),
                conversation_id=coalesce(r.conversation_id,w.conversation_id),worktree=coalesce(nullif(r.worktree,''),w.worktree),
                base=coalesce(r.delivery#>>'{rounds,-1,base}',w.base),
                after_tree=coalesce(r.delivery#>>'{rounds,-1,tree}',w.after_tree),
                approved_tree=CASE WHEN r.status='verified' THEN r.delivery#>>'{rounds,-1,tree}' ELSE w.approved_tree END,
                summary=CASE WHEN r.status='verified' THEN r.answer ELSE w.summary END,
                developer=coalesce(r.delivery#>'{rounds,0,developer}',w.developer),
                started_ms=coalesce(w.started_ms,run_ms(r.started_at)),
                ended_ms=CASE WHEN $2 IN ('done','stopped') THEN coalesce(w.ended_ms,
                    CASE WHEN $2='stopped' AND r.status<>'verified' THEN run_ms(r.finished_at) END,
                    run_ms(clock_timestamp())) END
             FROM work_items i LEFT JOIN runs r ON r.id=i.unit_run WHERE w.id=$1 AND i.id=w.id
             RETURNING w.ended_ms",
        )
        .bind(line.id)
        .bind(now.state)
        .bind(&waits)
        .fetch_one(&mut *tx)
        .await?;
    }
    let ready = |l: &&Line| {
        l.run.is_none() && l.state == "pending" && !l.on_hold && l.unmet(&lines).is_empty()
    };
    let busy = stepping
        || on_hold
        || status != "running"
        || lines.iter().any(|l| {
            ready(&l)
                || l.stepping
                || l.paused
                || matches!(l.status.as_deref(), Some("queued" | "running"))
                || l.state == "active" && !l.asks && (l.run.is_none() || l.local)
        });
    let stopped = lines
        .iter()
        .position(|l| l.state == "stopped" && (l.local || l.status.as_deref() != Some("verified")));
    if let Some(i) = stopped.filter(|_| !busy) {
        let why = standings[i]
            .waits
            .as_deref()
            .unwrap_or("This unit stopped.");
        let Some(stopping) = ask(&mut tx, id, &lines, &lines[i], why, branch).await? else {
            tx.commit().await?;
            return Ok(None);
        };
        tx.commit().await?;
        for run in stopping {
            crate::scheduler::interrupt(run);
        }
        app.private_changed_in(&owner, What::of(id));
        crate::scheduler::wake();
        wake();
        return Ok(None);
    }
    standstill::close(&mut tx, id, &STOPPED_UNIT).await?;
    // A report or the conclusion says its own progress, a pause too.
    if status == "running" && !stepping {
        changed |=
            sqlx::query("UPDATE runs SET progress=$2 WHERE id=$1 AND progress IS DISTINCT FROM $2")
                .bind(id)
                .bind(if on_hold {
                    format!("Paused · {}", summary(&lines, &standings, branch))
                } else {
                    summary(&lines, &standings, branch)
                })
                .execute(&mut *tx)
                .await?
                .rows_affected()
                > 0;
    }
    tx.commit().await?;
    if changed {
        app.private_changed_in(&owner, What::of(id));
    }
    if on_hold {
        return Ok(None);
    }
    let report = lines.iter().filter(ready).find(|l| !l.builds());
    Ok(Some(Due {
        start: lines
            .iter()
            .filter(ready)
            .filter(|l| l.builds())
            .map(|l| l.unit)
            .collect(),
        report: report
            .filter(|_| !stepping && status == "running")
            .map(|l| {
                lines
                    .iter()
                    .any(|other| other.builds() && l.requires.contains(&other.unit))
            }),
        conclude: !stepping && status == "running" && lines.iter().all(|l| l.state == "done"),
        first: lines.iter().all(|l| l.run.is_none() && l.state != "done"),
        merges: lines.iter().filter_map(|l| l.merge_sha.clone()).collect(),
        looks: lines
            .iter()
            .filter(|l| l.look)
            .filter_map(|l| Some((l.run?, l.id, l.apart)))
            .collect(),
        branch,
        land: lines
            .iter()
            .filter(|l| branch && l.status.as_deref() == Some("verified") && l.state == "active")
            .filter_map(|l| {
                Some(landing::Unit {
                    item: l.id,
                    unit: l.unit,
                    run: l.run?,
                })
            })
            .collect(),
    }))
}

/// The first stopped item in planned order owns this question. The sprint
/// row serializes this with a takeover from the chat or an ordinary skip.
async fn ask(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    lines: &[Line],
    line: &Line,
    why: &str,
    branch: bool,
) -> Result<Option<Vec<Uuid>>> {
    let unit = line.unit;
    let (number, previous, answer) = sqlx::query_as::<_, (i32, Option<String>, Option<String>)>(
        "SELECT w.number,s.what,s.answer FROM work_labels w
         LEFT JOIN standstills s ON s.subject=w.run_id AND s.kind=$2
           AND (s.state='open' OR (s.state='answered' AND s.applied_at IS NULL))
         WHERE w.run_id=$1",
    )
    .bind(id)
    .bind(STOPPED_UNIT.name)
    .fetch_one(&mut **tx)
    .await?;
    let what = format!("Sprint #{number} · unit {unit} stopped");
    // A stop belongs to cancel_run, even if it arrived during this look.
    if answer.as_deref() == Some("stop") {
        wake();
        return Ok(None);
    }
    let same = previous.as_deref() == Some(&what);
    if same && answer.is_none() {
        return Ok(None);
    }
    // A different unit may now be first: never transfer an earlier click.
    if previous.is_some() && !same {
        standstill::close(tx, id, &STOPPED_UNIT).await?;
    }
    let answer = standstill::take(tx, id, &STOPPED_UNIT)
        .await?
        .filter(|_| same);
    let Some(answer) = answer else {
        raise_unit(tx, id, lines, line, why, branch, &what).await?;
        return Ok(Some(vec![]));
    };
    let mut save = sqlx::Acquire::begin(&mut **tx).await?;
    match apply(&mut save, id, line, &answer).await {
        Ok(runs) => {
            save.commit().await?;
            Ok(Some(runs))
        }
        Err(error) => {
            save.rollback().await?;
            raise_unit(tx, id, lines, line, &super::reason(&error), branch, &what).await?;
            Ok(Some(vec![]))
        }
    }
}

async fn raise_unit(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    lines: &[Line],
    line: &Line,
    why: &str,
    branch: bool,
    what: &str,
) -> Result<()> {
    let unit = line.unit;
    let needs: Vec<_> = lines
        .iter()
        .map(|l| (l.unit, l.requires.as_slice()))
        .collect();
    let out = manage::with_what_needs(&needs, unit);
    let skip = branch
        && lines
            .iter()
            .any(|l| l.builds() && !l.skipped && !out.contains(&l.unit));
    let waiting: Vec<_> = lines
        .iter()
        .filter(|l| l.unit != unit && l.state != "done" && out.contains(&l.unit))
        .map(|l| l.unit.to_string())
        .collect();
    let done = lines
        .iter()
        .filter(|l| l.state == "done" && !l.skipped)
        .count();
    let word = if branch { "landed" } else { "done" };
    let mut meanwhile = format!("{done} of {} units {word}. ", lines.len());
    meanwhile += &match waiting.as_slice() {
        [] => "No other units wait for this one.".into(),
        [one] => format!("Unit {one} waits for unit {unit}."),
        [first @ .., last] => format!(
            "Units {} and {last} wait for unit {unit}.",
            first.join(", ")
        ),
    };
    if skip && !waiting.is_empty() {
        meanwhile += " Leaving it out leaves them out too.";
    }
    let card = STOPPED_UNIT
        .card(what, why, &meanwhile)
        .unit(unit, skip, line.ended_ms);
    standstill::raise(tx, id, card).await?;
    Ok(())
}

async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    line: &Line,
    answer: &str,
) -> Result<Vec<Uuid>> {
    if answer == "skip" {
        return manage::leave_out(tx, id, line.unit)
            .await
            .map(|(_, runs)| runs)
            .map_err(|e| anyhow::anyhow!(e.1));
    }
    ensure!(answer == "go", "The sprint is stopping.");
    if let Some(run) = line.run
        && line.status.as_deref() != Some("verified")
    {
        manage::go_on(tx, run).await?;
    }
    sqlx::query(
        "UPDATE work_items SET state=CASE WHEN unit_run IS NULL THEN 'pending' ELSE 'active' END,
        waits=NULL,ended_ms=NULL,on_hold=false WHERE id=$1",
    )
    .bind(line.id)
    .execute(&mut **tx)
    .await?;
    Ok(vec![])
}

/// The sprint's row, held: its plan, owner, status and whether a step of its
/// own is queued or running. None once it no longer waits for units.
pub(super) async fn open(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<Option<(Plan, String, String, bool)>> {
    let row = sqlx::query_as::<_, (Json<Plan>, String, String)>(
        "SELECT r.delivery,c.owner_login,r.status FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND r.kind='sprint' AND r.delivery->>'parallel'='true' AND NOT r.cancel_requested
           AND (r.status='running' OR (r.status='blocked' AND r.resume_at IS NOT NULL)) FOR UPDATE OF r",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((Json(mut plan), owner, status)) = row else {
        return Ok(None);
    };
    let Some(units) = super::items::load(&mut **tx, id).await? else {
        return Ok(None);
    };
    plan.set_units(units);
    let stepping = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM runs WHERE parent_run=$1 AND status IN ('queued','running'))",
    )
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(Some((plan, owner, status, stepping)))
}

async fn lines(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<Vec<Line>> {
    Ok(sqlx::query_as(LINES)
        .bind(id)
        .bind(pulls::secs(OUTSIDE))
        .bind(pulls::secs(TOLD))
        .fetch_all(&mut **tx)
        .await?)
}

#[derive(sqlx::FromRow)]
pub(crate) struct Project {
    pub(super) id: Uuid,
    pub(super) path: String,
    repository: Option<String>,
    revision: Option<i64>,
    pub(super) worktree: String,
}

/// Where the sprint's project and its own checkout are.
pub(crate) async fn project(app: &App, id: Uuid) -> Result<Project> {
    Ok(sqlx::query_as::<_, Project>(
        "SELECT p.id,p.path,g.repository,g.revision,r.worktree FROM runs r
         JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
         LEFT JOIN github_projects g ON g.project_id=p.id AND g.repository<>''
         WHERE r.id=$1",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?)
}

/// Look at one sprint: record where its units stand, start what is ready,
/// and move the sprint itself on when its turn comes.
pub(super) async fn tend(app: &App, id: Uuid) -> Result<()> {
    if super::held(app, id).await? {
        return Ok(());
    }
    let attempt = Attempt::Look(id);
    match move_on(app, id).await {
        Ok(()) => attempt.succeeded(),
        Err(error) => {
            let line = format!("Could not move the sprint on: {}", super::reason(&error));
            super::failed(app, id, attempt, &line).await?;
        }
    }
    Ok(())
}

async fn move_on(app: &App, id: Uuid) -> Result<()> {
    let Some(due) = follow(app, id).await? else {
        return Ok(());
    };
    if due.branch {
        return landing::tend(app, id, due).await;
    }
    let still = due.start.is_empty() && due.report.is_none() && !due.conclude;
    if still && due.looks.is_empty() {
        return Ok(());
    }
    if due.report == Some(false) && due.start.is_empty() && due.looks.is_empty() {
        super::advance_one(app, id).await?;
        return Ok(());
    }
    crate::worktrees::open_for(app, id).await?;
    let project = project(app, id).await?;
    let (repo, own) = (
        PathBuf::from(&project.path),
        PathBuf::from(&project.worktree),
    );
    let planned = runner::base_revision(&repo, &own).await?;
    // What is merged after this moment is for the next look.
    let seen: String = sqlx::query_scalar("SELECT clock_timestamp()::text")
        .fetch_one(&app.db)
        .await?;
    let base = match default_branch(app, &project, &planned, &due.merges).await {
        Ok(base) => base,
        Err(error) => {
            // The next look tries again; the line says why nothing starts.
            if still {
                return Ok(());
            }
            return Err(error.context("Waiting for GitHub"));
        }
    };
    if due.first && !runner::follow::ancestor(&repo, &planned, &base).await? {
        // The checkout holds commits GitHub does not have: pull requests
        // from the default branch would miss them. Unit by unit, as before.
        return one_by_one(app, id).await;
    }
    for unit in &due.start {
        let result = start(app, id, *unit, project.id, &repo, &base, &seen).await;
        attempted(app, id, *unit, "start", result).await?;
    }
    for (run, item, apart) in &due.looks {
        look(app, *run, *item, *apart, &repo, &base, &seen).await?;
    }
    if due.report == Some(true) || due.conclude {
        runner::move_to(&own, &base).await?;
    }
    if due.conclude {
        let mut tx = app.db.begin().await?;
        let Some((mut plan, _, _, false)) = open(&mut tx, id).await? else {
            return Ok(());
        };
        if !lines(&mut tx, id).await?.iter().all(|l| l.state == "done") {
            return Ok(());
        }
        plan.all_merged(&base);
        sqlx::query("UPDATE runs SET delivery=$2 WHERE id=$1")
            .bind(id)
            .bind(Json(&plan))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    if due.report.is_some() || due.conclude {
        super::advance_one(app, id).await?;
    }
    Ok(())
}

/// The default branch as GitHub has it now, fetched, with every merge the
/// host knows of in it.
pub(crate) async fn default_branch(
    app: &App,
    project: &Project,
    have: &str,
    merges: &[String],
) -> Result<String> {
    let name = project
        .repository
        .as_deref()
        .context("connect the project under Settings → GitHub")?;
    let described = Repository {
        db: &app.db,
        project: project.id,
        revision: project.revision.unwrap_or(0),
        name,
    }
    .describe()
    .await
    .context("it did not answer")?;
    let branch = described["default_branch"].as_str().unwrap_or_default();
    let repo = PathBuf::from(&project.path);
    let base = sync::fetch(project.id, &repo, name, branch, have)
        .await
        .context("the default branch could not be fetched")?;
    for merge in merges {
        ensure!(
            runner::follow::ancestor(&repo, merge, &base)
                .await
                .unwrap_or(false),
            "the last merge is not on the default branch yet"
        );
    }
    Ok(base)
}

/// Count only this item's attempts. A failing start or join never
/// prevents trying the other ready units in this pass.
pub(super) async fn attempted<T>(
    app: &App,
    id: Uuid,
    unit: i32,
    action: &str,
    result: Result<T>,
) -> Result<Option<T>> {
    let attempt = Attempt::Unit(id, unit);
    let error = match result {
        Ok(value) => {
            attempt.succeeded();
            return Ok(Some(value));
        }
        Err(error) => error,
    };
    let text = format!("Unit {unit} cannot {action}: {}", super::reason(&error));
    super::failed(app, id, attempt, &text).await?;
    Ok(None)
}

/// Nothing started yet: the units go one after another in the sprint's own
/// checkout, and the sprint ends in one pull request.
async fn one_by_one(app: &App, id: Uuid) -> Result<()> {
    let mut tx = app.db.begin().await?;
    let Some((mut plan, _, _, _)) = open(&mut tx, id).await? else {
        return Ok(());
    };
    plan.one_by_one();
    sqlx::query("UPDATE runs SET delivery=$2 WHERE id=$1")
        .bind(id)
        .bind(Json(&plan))
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE work_items SET waits=NULL WHERE run_id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    super::advance_one(app, id).await?;
    Ok(())
}

/// Compare an approved unit with the default branch at `base`, and queue it
/// to be brought up to date where it has to be. Otherwise it stands as it is,
/// and a merge that waited for this look goes on.
async fn look(
    app: &App,
    run: Uuid,
    item: i64,
    apart: bool,
    repo: &std::path::Path,
    base: &str,
    seen: &str,
) -> Result<()> {
    let queued = crate::delivery::sync::follow(app, run, repo, base, apart)
        .await
        .unwrap_or_else(|error| {
            // GitHub's own check of the merge still stands before any merge.
            eprintln!("Could not sync unit {run} with the default branch: {error:#}");
            Follow::Clean
        });
    sqlx::query("UPDATE work_items SET seen_at=$2::timestamptz WHERE id=$1")
        .bind(item)
        .bind(seen)
        .execute(&app.db)
        .await?;
    if queued == Follow::Back {
        wake();
        return Ok(());
    }
    let waited = sqlx::query(
        "UPDATE pull_requests SET merge_next_at=now() WHERE run_id=$1 AND merge_wait='behind' AND state='open'",
    )
    .bind(run)
    .execute(&app.db)
    .await?;
    if waited.rows_affected() > 0 {
        crate::github::merge::wake();
    }
    Ok(())
}

/// Whether a unit's pull request waits for that look before it is merged.
pub(crate) async fn looks_first(db: &sqlx::PgPool, pull: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM pull_requests p JOIN work_items w ON w.unit_run=p.run_id
            JOIN runs s ON s.id=w.run_id
            WHERE p.id=$1 AND NOT s.cancel_requested AND base_moved(w)
              AND (s.status='running' OR (s.status='blocked' AND s.resume_at IS NOT NULL)))",
    )
    .bind(pull)
    .fetch_one(db)
    .await
}

/// Launch one unit from `base`: its chat, worktree and run. The scheduler
/// gives it a seat and a turn like any other work.
pub(super) async fn start(
    app: &App,
    id: Uuid,
    unit: i32,
    project: Uuid,
    repo: &std::path::Path,
    base: &str,
    seen: &str,
) -> Result<()> {
    let (chat, run) = (Uuid::new_v4(), Uuid::new_v4());
    let tree = app.cfg.state.join("worktrees").join(chat.to_string());
    runner::place(repo, &tree, base).await?;
    let launched = launch(app, id, unit, project, chat, run, seen).await;
    if !matches!(launched, Ok(true)) {
        // Cancelled meanwhile, or not saved: nothing refers to it.
        let _ = runner::unplace(repo, &tree).await;
    }
    if launched? {
        app.changed_in(What::of(run).on(About::Queue));
        crate::scheduler::wake();
        wake();
    }
    Ok(())
}

async fn launch(
    app: &App,
    id: Uuid,
    unit: i32,
    project: Uuid,
    chat: Uuid,
    run: Uuid,
    seen: &str,
) -> Result<bool> {
    let mut tx = app.db.begin().await?;
    let Some((plan, owner, _, _)) = open(&mut tx, id).await? else {
        return Ok(false);
    };
    let item = sqlx::query_as::<_, (i64, String, String, i32, i64)>(
        "SELECT w.id,w.title,unit_task(w),l.number,(SELECT count(*) FROM work_items o WHERE o.run_id=w.run_id)
         FROM work_items w JOIN work_labels l ON l.run_id=w.run_id
         WHERE w.run_id=$1 AND w.unit=$2 AND w.unit_run IS NULL AND w.state='pending' FOR UPDATE OF w",
    )
    .bind(id)
    .bind(unit)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((item, title, task, number, units)) = item else {
        return Ok(false);
    };
    let plan = plan.for_unit(id, unit as usize)?;
    sqlx::query(
        "INSERT INTO conversations(id,project_id,owner_login,title,role) VALUES($1,$2,$3,$4,'DEV')",
    )
    .bind(chat)
    .bind(project)
    .bind(&owner)
    .bind(
        crate::labels::single_line(&title)
            .chars()
            .take(78)
            .collect::<String>(),
    )
    .execute(&mut *tx)
    .await?;
    // A unit is unassigned until its first DEV turn actually starts.
    // Concurrent launches must not all preselect the same free lane.
    // On the sprint's own terms, as it was launched.
    sqlx::query(
        "INSERT INTO runs(id,conversation_id,prompt,kind,dev,verify,feature_id,feature_context,machine_id,
            environment_revision,packs,pack_versions,revit_year,delivery,session_decisions,named_checks,
            workload,provider,model,effort,model_override,lead_policy,sprint_run,sprint_item,sprint_launched)
         SELECT $2,$3,$4||E'\\n\\nThe sprint''s request, for context:\\n'||r.prompt,'build',r.dev,r.verify,r.feature_id,
            r.feature_context,r.machine_id,r.environment_revision,r.packs,r.pack_versions,r.revit_year,$5,
            r.session_decisions,r.named_checks,r.workload,r.provider,r.model,r.effort,r.model_override,
            r.lead_policy,r.id,$6,true
         FROM runs r WHERE r.id=$1",
    )
    .bind(id)
    .bind(run)
    .bind(chat)
    .bind(format!(
        "{title}\n\n{task}\n\nUnit {unit} of {units} in Sprint #{number}."
    ))
    .bind(Json(&plan))
    .bind(item)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO run_scope(run_id,file,body) SELECT $2,file,body FROM run_scope WHERE run_id=$1")
        .bind(id)
        .bind(run)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE work_items SET unit_run=$2,conversation_id=$3,state='active',waits=NULL,seen_at=$4::timestamptz
         WHERE id=$1",
    )
    .bind(item)
    .bind(run)
    .bind(chat)
    .bind(seen)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// A report that could not be written does not end a sprint whose units run
/// beside it: what builds on it looks for itself. False for any other step.
pub(super) async fn no_report(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    step: Uuid,
    error: &str,
) -> Result<bool> {
    let noted = sqlx::query(
        "UPDATE work_items w SET state='done',summary='No report. '||left($3,2000),
            ended_ms=run_ms(clock_timestamp())
         FROM runs s WHERE s.id=$2 AND s.step='unit' AND w.id=s.item_id AND w.run_id=$1 AND w.kind='report'",
    )
    .bind(id)
    .bind(step)
    .bind(error)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        > 0;
    if noted {
        sqlx::query(
            "UPDATE runs SET delivery=jsonb_set(delivery,'{active_unit}','null') WHERE id=$1",
        )
        .bind(id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(noted)
}

/// The unit a chat builds, when a person goes on with it there: the last run
/// of that unit ended without an approval and its sprint still waits. The
/// new run takes the unit over, to the same spec.
pub(crate) async fn unit_of(
    tx: &mut Transaction<'_, Postgres>,
    chat: Uuid,
) -> sqlx::Result<Option<(Uuid, i64, Plan, String)>> {
    Ok(sqlx::query_as::<_, (Uuid, i64, Json<Plan>, String)>(
        "SELECT s.id,w.id,r.delivery,w.title||E'\n\n'||unit_task(w) FROM work_items w JOIN runs r ON r.id=w.unit_run
         JOIN runs s ON s.id=w.run_id
         WHERE r.conversation_id=$1 AND w.state<>'done' AND r.status IN ('blocked','failed','cancelled')
           AND s.status IN ('running','blocked') AND NOT s.cancel_requested AND s.delivery->>'parallel'='true'
         FOR NO KEY UPDATE OF s",
    )
    .bind(chat)
    .fetch_optional(&mut **tx)
    .await?
    .map(|(sprint, item, Json(plan), task)| (sprint, item, plan, task)))
}

/// Record that `run` builds the unit now.
pub(crate) async fn takes_over(
    tx: &mut Transaction<'_, Postgres>,
    item: i64,
    run: Uuid,
) -> sqlx::Result<()> {
    let sprint = sqlx::query_scalar(
        "UPDATE work_items SET unit_run=$2,state='active',waits=NULL,ended_ms=NULL
         WHERE id=$1 RETURNING run_id",
    )
    .bind(item)
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    standstill::close(tx, sprint, &STOPPED_UNIT).await?;
    wake();
    Ok(())
}

/// Stop the running units of a sprint that was just cancelled: their rows
/// say so already.
pub(crate) async fn stop_units(app: &App, sprint: Uuid) -> sqlx::Result<()> {
    let mut tx = app.db.begin().await?;
    sqlx::query("SELECT FROM runs WHERE id=$1 FOR UPDATE")
        .bind(sprint)
        .execute(&mut *tx)
        .await?;
    for kind in [&STOPPED_UNIT, &HOST_FAILURE] {
        standstill::close(&mut tx, sprint, kind).await?;
        standstill::take(&mut tx, sprint, kind).await?;
    }
    tx.commit().await?;
    let units: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM runs WHERE sprint_run=$1 AND cancel_requested AND status='running'",
    )
    .bind(sprint)
    .fetch_all(&app.db)
    .await?;
    for id in units {
        crate::scheduler::interrupt(id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(unit: i32, requires: &[i32], status: Option<&str>) -> Line {
        Line {
            id: unit.into(),
            unit,
            kind: "build".into(),
            requires: requires.to_vec(),
            state: "pending".into(),
            waits: None,
            ended_ms: None,
            run: status.map(|_| Uuid::nil()),
            status: status.map(str::to_owned),
            reason: None,
            asks: false,
            paused: false,
            empty: false,
            number: None,
            pull: None,
            merge_wait: None,
            granted: false,
            merged: false,
            merge_sha: None,
            note: None,
            look: false,
            apart: false,
            on_hold: false,
            stepping: false,
            local: false,
            landed: None,
            skipped: false,
        }
    }

    fn approved(unit: i32, number: i32) -> Line {
        Line {
            number: Some(number),
            pull: Some("open".into()),
            state: "active".into(),
            ..line(unit, &[], Some("verified"))
        }
    }

    fn waits(lines: &[Line], n: usize) -> (&'static str, String) {
        let s = lines[n].standing(lines);
        (s.state, s.waits.unwrap_or_default())
    }

    #[test]
    fn an_approved_unit_waits_for_the_persons_merge_and_says_what_it_starts() {
        let mut lines = vec![
            approved(1, 12),
            line(2, &[1], None),
            line(3, &[], Some("running")),
        ];
        assert_eq!(
            waits(&lines, 0),
            ("active", "Waits for you to merge #12".into())
        );
        assert_eq!(
            waits(&lines, 1),
            ("pending", "Starts when you merge #12".into())
        );
        assert_eq!(waits(&lines, 2), ("active", String::new()));
        let all: Vec<_> = lines.iter().map(|l| l.standing(&lines)).collect();
        assert_eq!(
            summary(&lines, &all, false),
            "0 of 3 units done · Merge #12 to start unit 2"
        );
        // With their word it waits for GitHub, and asks for nothing.
        lines[0].granted = true;
        lines[0].merge_wait = Some("checks_running".into());
        assert_eq!(waits(&lines, 0).1, "#12 merges when its checks pass");
        assert_eq!(waits(&lines, 1).1, "Starts after unit 1");
        assert!(lines[0].standing(&lines).yours.is_none());
        lines[0].merged = true;
        assert_eq!(waits(&lines, 0), ("done", String::new()));
    }

    #[test]
    fn a_unit_that_stops_or_asks_holds_up_only_what_needs_it() {
        let mut lines = vec![
            line(1, &[], Some("failed")),
            line(2, &[], Some("blocked")),
            line(3, &[1, 2], None),
        ];
        lines[1].asks = true;
        assert_eq!(waits(&lines, 0).0, "stopped");
        assert_eq!(waits(&lines, 1), ("active", "Waits for your answer".into()));
        assert_eq!(waits(&lines, 2).1, "Starts after units 1 and 2");
        lines[1].asks = false;
        lines[1].paused = true;
        assert_eq!(waits(&lines, 1).0, "active");
        assert!(lines[1].standing(&lines).yours.is_none());
    }

    #[test]
    fn a_unit_on_the_sprint_branch_needs_no_merge_and_may_be_left_out() {
        let mut lines = vec![
            line(1, &[], Some("verified")),
            line(2, &[1], None),
            line(3, &[], Some("failed")),
        ];
        lines[0].local = true;
        assert_eq!(
            waits(&lines, 0),
            ("active", "Joining the sprint branch".into())
        );
        assert_eq!(waits(&lines, 1).1, "Starts after unit 1");
        lines[0].landed = Some("abc".into());
        assert_eq!(waits(&lines, 0).0, "done");
        assert_eq!(waits(&lines, 2).0, "stopped");
        lines[2].skipped = true;
        assert_eq!(waits(&lines, 2), ("done", "Left out".into()));
        let all: Vec<_> = lines.iter().map(|l| l.standing(&lines)).collect();
        assert_eq!(
            summary(&lines, &all, true),
            "1 of 3 units landed · 1 left out"
        );
    }

    #[test]
    fn an_approved_unit_without_a_change_needs_no_merge() {
        let mut lines = vec![line(1, &[], Some("verified"))];
        assert_eq!(waits(&lines, 0).1, "Opening its pull request");
        lines[0].note = Some("Draft PR held · possible secret found".into());
        assert_eq!(waits(&lines, 0).1, "Draft PR held · possible secret found");
        lines[0].empty = true;
        assert_eq!(waits(&lines, 0).0, "done");
    }
}
