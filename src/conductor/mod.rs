//! A reviewed Build or a sprint runs as durable steps. The launch run is the
//! envelope the operator sees ("the sprint"): its record, steering,
//! questions, usage and timeline stay on it. Each model turn and host check
//! (plan, each unit's development, each check, each review, each repair, the
//! conclusion) is a child run with its parent, step, round and work item.
//! The scheduler admits a step like any turn, on a seat of the step's role.
//!
//! The units of a sprint can run side by side: each is then an envelope of
//! its own under the sprint's (`parallel`), and lands on the sprint's branch
//! once it is approved (`landing`).
//!
//! The conductor is mechanics only. When a step ends, or an envelope is
//! launched or resumed, it reads the recorded state (`delivery::Next`),
//! queues the one step that comes next, and stops when the work concluded,
//! waits on the operator, or was cancelled. Models still plan, build,
//! review and conclude; the steps in `crate::delivery` carry their judgement.
//!
//! A step is safe to run again: it first checks that the recorded state still
//! asks for it (a finished step's results are written with it), and host
//! steps check whether their effect already happened. After a restart a step
//! that was running goes back in the queue with a note (`recover`).
pub(crate) mod items;
mod landing;
pub(crate) mod merging;
pub(crate) mod parallel;
pub(crate) mod recover;
#[cfg(test)]
mod standstill_tests;
mod steps;

pub(crate) use steps::turn;

use crate::{
    App,
    changes::What,
    delivery::Next,
    standstill::{self, HOST_FAILURE, STOPPED_UNIT},
};
use anyhow::Result;
use sqlx::{Acquire, Postgres, Transaction, types::Json};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
use uuid::Uuid;

/// One step of conducted work, as its row records it.
#[derive(Clone)]
pub(crate) struct Step {
    pub id: Uuid,
    pub parent: Uuid,
    pub next: Next,
    /// Times the server restarted during this step.
    pub restarts: i32,
    /// The first step after the envelope started or resumed.
    pub opening: bool,
}

impl Step {
    pub(crate) async fn load(app: &App, id: Uuid) -> Result<Option<Step>> {
        let row = sqlx::query_as::<_, (Uuid, String, Option<i32>, Option<i32>, i32, bool)>(
            "SELECT r.parent_run,r.step,r.step_round,w.unit,r.restarts,r.opening
             FROM runs r LEFT JOIN work_items w ON w.id=r.item_id
             WHERE r.id=$1 AND r.parent_run IS NOT NULL",
        )
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
        let Some((parent, step, round, unit, restarts, opening)) = row else {
            return Ok(None);
        };
        let next = Next::from_row(&step, round, unit)
            .ok_or_else(|| anyhow::anyhow!("This step record is incomplete."))?;
        Ok(Some(Step {
            id,
            parent,
            next,
            restarts,
            opening,
        }))
    }
}

/// A successful look at the sprint must not reset a failing join or
/// enqueue inside that look. Only the streak lives in memory; the stopped
/// work item or open question is the durable brake.
#[derive(Clone, Copy, Hash, Eq, PartialEq)]
enum Attempt {
    Look(Uuid),
    Unit(Uuid, i32),
    Queue(Uuid),
}

static FAILURES: LazyLock<Mutex<HashMap<Attempt, usize>>> = LazyLock::new(Mutex::default);

impl Attempt {
    fn succeeded(self) {
        FAILURES.lock().expect("host failures").remove(&self);
    }

    fn exhausted(self) -> bool {
        let mut failures = FAILURES.lock().expect("host failures");
        let count = failures.entry(self).or_default();
        *count += 1;
        *count >= standstill::HOST_FAILURES
    }
}

fn reason(error: &anyhow::Error) -> String {
    let text = crate::vault::scrub::scrub_owned(format!("{error:#}").replace('\0', ""));
    crate::labels::single_line(&text)
        .chars()
        .take(240)
        .collect()
}

/// Check before opening a checkout or even decoding a broken plan. A stop
/// goes through the person's ordinary cancel, which also retires the card.
async fn held(app: &App, id: Uuid) -> Result<bool> {
    let row = sqlx::query_as::<_, (String, Option<String>, String, bool)>(
        "SELECT s.kind,s.answer,s.owner_login,r.progress<>standstill_line(s)
         FROM standstills s JOIN runs r ON r.id=s.subject
         WHERE s.subject=$1 AND s.kind IN ($2,$3)
           AND (s.state='open' OR (s.state='answered' AND s.applied_at IS NULL))",
    )
    .bind(id)
    .bind(HOST_FAILURE.name)
    .bind(STOPPED_UNIT.name)
    .fetch_optional(&app.db)
    .await?;
    let Some((kind, answer, login, restore)) = row else {
        return Ok(false);
    };
    if answer.as_deref() == Some("stop") {
        crate::api::cancel_run(app, &login, id)
            .await
            .map_err(|e| anyhow::anyhow!(e.1))?;
        return Ok(true);
    }
    if answer.is_none() && restore {
        // Recovery may have replaced the line with a restart notice.
        sqlx::query(
            "UPDATE runs r SET progress=standstill_line(s) FROM standstills s
            WHERE r.id=$1 AND s.subject=r.id AND s.kind=$2 AND s.state='open'
              AND r.status IN ('queued','running') AND NOT r.cancel_requested",
        )
        .bind(id)
        .bind(&kind)
        .execute(&app.db)
        .await?;
    }
    if kind == STOPPED_UNIT.name {
        return Ok(false); // follow checks whether the unit still needs us
    }
    if answer.is_none() {
        return Ok(true);
    }
    let mut tx = app.db.begin().await?;
    sqlx::query("SELECT FROM runs WHERE id=$1 FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if standstill::take(&mut tx, id, &HOST_FAILURE).await?.as_deref() == Some("go")
        && sqlx::query_scalar::<_, bool>(
            "SELECT status='blocked' AND question IS NULL AND NOT cancel_requested FROM runs WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?
    {
        crate::delivery::manage::go_on(&mut tx, id).await?;
    }
    tx.commit().await?;
    Ok(false)
}

async fn failed(app: &App, id: Uuid, attempt: Attempt, message: &str) -> Result<()> {
    let mut tx = app.db.begin().await?;
    let row = sqlx::query_as::<_, (String, Option<Uuid>, String)>(
        "SELECT c.owner_login,r.sprint_run,w.label||' #'||w.number
         FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN work_labels w ON w.run_id=r.id
         WHERE r.id=$1 AND r.status IN ('queued','running') AND NOT r.cancel_requested AND NOT r.on_hold
           AND ($2 OR NOT EXISTS(SELECT FROM runs s WHERE s.parent_run=r.id AND s.status IN ('queued','running')))
         FOR UPDATE OF r",
    )
    .bind(id)
    .bind(matches!(attempt, Attempt::Unit(..)))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((owner, sprint, name)) = row else {
        return Ok(());
    };
    let stopped = attempt.exhausted();
    let stop_run = stopped && !matches!(attempt, Attempt::Unit(..));
    if stop_run && sprint.is_none() {
        standstill::close(&mut tx, id, &STOPPED_UNIT).await?;
        let what = format!("{name} stopped");
        let card = HOST_FAILURE.card(
            &what,
            message,
            "This work waits for you. Other work continues.",
        );
        standstill::raise(&mut tx, id, card).await?;
    } else {
        sqlx::query(
            "UPDATE runs SET progress=$2,
            status=CASE WHEN $3 THEN 'blocked' ELSE status END,
            finished_at=CASE WHEN $3 THEN now() ELSE finished_at END WHERE id=$1",
        )
        .bind(id)
        .bind(message)
        .bind(stop_run)
        .execute(&mut *tx)
        .await?;
    }
    if let Attempt::Unit(_, unit) = attempt {
        // A stopped report must also be excluded by Plan::sprint_step.
        sqlx::query(
            "UPDATE work_items SET waits=left($3,240),
                state=CASE WHEN $4 THEN 'stopped' ELSE state END,
                on_hold=on_hold OR ($4 AND kind='report'),
                ended_ms=CASE WHEN $4 THEN run_ms(clock_timestamp()) ELSE ended_ms END
             WHERE run_id=$1 AND unit=$2 AND state<>'done' AND landed IS NULL",
        )
        .bind(id)
        .bind(unit)
        .bind(message)
        .bind(stopped)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if stopped {
        attempt.succeeded();
        parallel::wake();
    }
    app.private_changed_in(&owner, What::of(id));
    Ok(())
}

/// Envelopes that need a step: launched, resumed by the operator or a
/// reset, or whose last step just ended. Each moves on in its own
/// transaction; one that cannot is reported and retried on the next pass.
pub(crate) async fn advance(app: &App) -> Result<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        // A sprint whose units run side by side waits for them: `parallel`
        // says when it goes on. So does `merging` for approved work.
        "WITH due AS (
            SELECT e.id FROM runs e WHERE e.conducted AND e.status IN ('queued','running')
              AND (e.status='queued' OR e.cancel_requested
                   OR (e.delivery->>'parallel' IS NULL AND e.delivery->>'stage'<>'merging'))
              AND NOT EXISTS (SELECT FROM runs s WHERE s.parent_run=e.id AND s.status IN ('queued','running'))
            UNION SELECT subject FROM standstills WHERE kind='host_failure'
                AND state='answered' AND applied_at IS NULL
         ) SELECT e.id FROM due JOIN runs e USING(id) ORDER BY e.created_at,e.id",
    )
    .fetch_all(&app.db)
    .await?;
    for id in ids {
        if let Err(error) = advance_one(app, id).await {
            eprintln!("Could not advance work {id}: {error:#}");
        }
    }
    Ok(())
}

async fn stopped_card(tx: &mut Transaction<'_, Postgres>, run: Uuid) -> Result<()> {
    let why: Option<String> = sqlx::query_scalar(
        "SELECT left(r.progress,240) FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 AND r.status='blocked' AND NOT r.cancel_requested
           AND r.question IS NULL AND r.resume_at IS NULL AND r.sprint_run IS NULL
           AND c.project_id IS NOT NULL",
    )
    .bind(run)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(why) = why {
        let card = HOST_FAILURE.card("Work stopped", &why, "Other work continues.");
        standstill::raise(tx, run, card).await?;
    }
    Ok(())
}

/// Park the same step without a seat until the engine's next retry.
pub(crate) async fn retry_step(
    app: &App,
    run: Uuid,
    step: Uuid,
    why: &str,
    borrowed: bool,
) -> Result<bool> {
    let mut tx = app.db.begin().await?;
    if !sqlx::query_scalar::<_, bool>(
        "SELECT status='running' AND NOT cancel_requested FROM runs WHERE id=$1 FOR UPDATE",
    )
    .bind(run)
    .fetch_one(&mut *tx)
    .await?
    {
        return Ok(false);
    }
    let retry = if borrowed {
        crate::resume::borrowed(&mut tx, "runs", step).await?
    } else {
        crate::resume::later(&mut *tx, "runs", step, Some(3), None).await?
    };
    if !retry {
        return Ok(false);
    }
    sqlx::query(
        "UPDATE runs SET status='queued',opening=opening AND $3,progress=$2,held=NULL,
            machine_wait_since=CASE WHEN $3 THEN machine_wait_since END
         WHERE id=$1 AND status='running' AND NOT cancel_requested",
    )
    .bind(step)
    .bind(why)
    .bind(borrowed)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE runs SET progress=$2 WHERE id=$1")
        .bind(run)
        .bind(why)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

/// How a step's turn ended, recorded with what comes next.
pub(crate) struct Ended<'a> {
    pub step: Uuid,
    /// The error that ended the step, and with it the work.
    pub error: Option<&'a str>,
    /// The host was stopping.
    pub stopping: bool,
}

const STEP_STOPPED: &str = "You stopped this step. Try again to continue.";

/// Queue the next step of one envelope, if it needs one now.
pub(crate) async fn advance_one(app: &App, id: Uuid) -> Result<bool> {
    if held(app, id).await? {
        return Ok(false);
    }
    match advance_after(app, id, None).await {
        Ok(moved) => Ok(moved),
        Err(error) => {
            let line = format!("Could not advance this work: {}", reason(&error));
            failed(app, id, Attempt::Queue(id), &line).await?;
            Ok(false)
        }
    }
}

/// Record a step's end and queue what comes next in one transaction, so
/// the work never looks idle in between (its turn passes to the next step).
pub(crate) async fn advance_after(app: &App, id: Uuid, ended: Option<Ended<'_>>) -> Result<bool> {
    let mut tx = app.db.begin().await?;
    // The envelope first, then its steps: the order a cancel takes.
    let Some((status, cancel, conducted, plan, login)) = sqlx::query_as::<
        _,
        (
            String,
            bool,
            bool,
            Option<Json<crate::delivery::Plan>>,
            String,
        ),
    >(
        "SELECT r.status,r.cancel_requested,r.conducted,r.delivery,c.owner_login FROM runs r
             JOIN conversations c ON c.id=r.conversation_id
             WHERE r.id=$1 FOR UPDATE OF r",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(false);
    };
    let mut error = ended.as_ref().and_then(|end| end.error);
    if let Some(ended) = &ended {
        let stopped = sqlx::query_scalar::<_, bool>(
            "UPDATE runs s SET finished_at=now(),
                status=CASE WHEN s.cancel_requested THEN 'cancelled' WHEN $2::text IS NULL THEN 'complete' ELSE 'failed' END,
                progress=CASE WHEN s.cancel_requested THEN 'Cancelled' ELSE coalesce($2,'Done') END
             WHERE s.id=$1 AND s.parent_run=$3 AND s.status='running' RETURNING s.cancel_requested",
        )
        .bind(ended.step)
        .bind(ended.error)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let stopped = stopped == Some(true) && !cancel;
        if stopped {
            error = Some(STEP_STOPPED);
        }
        if let Some(error) = error {
            let report = !cancel && !stopped && plan.as_ref().is_some_and(|p| p.side_by_side());
            if !(report && parallel::no_report(&mut tx, id, ended.step, error).await?) {
                crate::jobs::fail(&mut *tx, id, error, ended.stopping).await?;
            }
        }
    }
    let unit = plan
        .as_ref()
        .is_some_and(|p| p.side_by_side() || p.part().is_some());
    let finish = |tx: sqlx::Transaction<'static, sqlx::Postgres>, changed: bool| async move {
        tx.commit().await?;
        if changed {
            app.private_changed_in(&login, What::of(id));
        }
        // A failed enqueue alone must not wake its own retry. A step
        // ending still moves the sprint, and failed() wakes it on stop.
        if unit && changed {
            parallel::wake();
        }
        anyhow::Ok(changed)
    };
    let status = if error.is_some() {
        sqlx::query_scalar::<_, String>("SELECT status FROM runs WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
    } else {
        status
    };
    let open = conducted && matches!(status.as_str(), "queued" | "running");
    if conducted && status == "blocked" && error.is_some() {
        stopped_card(&mut tx, id).await?;
    }
    let Some(plan) = plan.filter(|_| open) else {
        return finish(tx, ended.is_some()).await;
    };
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM runs WHERE parent_run=$1 AND status IN ('queued','running'))",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?
    {
        return finish(tx, ended.is_some()).await;
    }
    // A cancel that arrived while the last step wound down ends the work.
    if cancel {
        sqlx::query(
            "UPDATE runs SET status='cancelled',progress='Cancelled',finished_at=coalesce(finished_at,now())
             WHERE id=$1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
        return finish(tx, true).await;
    }
    // A failed INSERT must not roll the completed step back to running:
    // keep the handoff atomic on success, roll back just the queue on error.
    let mut save = tx.begin().await?;
    let mut plan = plan.0;
    let result = queue(&mut save, id, &mut plan, &status).await;
    // Reports run on the sprint itself but still belong to one item.
    let attempt = match plan.next() {
        Some(Next::Unit(unit)) if plan.side_by_side() => Attempt::Unit(id, unit as i32),
        _ => Attempt::Queue(id),
    };
    let queued = match result {
        Ok(queued) => {
            save.commit().await?;
            queued
        }
        Err(error) => {
            save.rollback().await?;
            finish(tx, ended.is_some()).await?;
            let line = match attempt {
                Attempt::Unit(_, unit) => {
                    format!("Unit {unit} cannot start its report: {}", reason(&error))
                }
                _ => format!("Could not queue the next step: {}", reason(&error)),
            };
            failed(app, id, attempt, &line).await?;
            return Ok(false);
        }
    };
    finish(tx, queued || ended.is_some()).await?;
    if queued {
        attempt.succeeded();
        crate::scheduler::wake();
    }
    Ok(queued)
}

async fn queue(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    plan: &mut crate::delivery::Plan,
    status: &str,
) -> Result<bool> {
    if let Some(units) = items::load(&mut **tx, id).await? {
        plan.set_units(units);
    }
    // Started or resumed: the envelope stays queued until its first step is
    // admitted (`progress::claim`), then runs until it concludes or waits on
    // a person, holding no turn and no seat of its own.
    let opening = status == "queued";
    let next = plan.next();
    if next.is_none() && (plan.side_by_side() || plan.merging()) {
        return Ok(false);
    }
    // A step that ended without moving the record on would be queued again
    // forever. Between two steps of running work that is a defect: stop for
    // a person. (A limit or a switch repeats a step through a requeue.)
    let repeated = match &next {
        Some(next) if !opening => sqlx::query_scalar::<_, bool>(
            "SELECT s.status='complete' AND s.step=$2 AND s.step_round IS NOT DISTINCT FROM $3
                AND (SELECT unit FROM work_items WHERE id=s.item_id) IS NOT DISTINCT FROM $4
             FROM runs s WHERE s.parent_run=$1 ORDER BY s.created_at DESC,s.id DESC LIMIT 1",
        )
        .bind(id)
        .bind(next.kind())
        .bind(next.round().map(|r| r as i32))
        .bind(next.unit().map(|u| u as i32))
        .fetch_optional(&mut **tx)
        .await?
        .unwrap_or(false),
        _ => false,
    };
    let Some(next) = next.filter(|_| !repeated) else {
        // The record asks for nothing more, yet the work is open: say so
        // rather than leave it running with nothing behind it.
        sqlx::query(
            "UPDATE runs SET status='blocked',finished_at=now(),
                progress='The work stopped between steps. Inspect the worktree and the record before launching again.'
             WHERE id=$1",
        )
        .bind(id)
        .execute(&mut **tx)
        .await?;
        stopped_card(tx, id).await?;
        return Ok(true);
    };
    enqueue(tx, id, plan, &next, opening).await?;
    Ok(true)
}

/// Insert the step as a queued child run, on its seat's likely model.
async fn enqueue(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    plan: &crate::delivery::Plan,
    next: &Next,
    opening: bool,
) -> Result<()> {
    let seat = next.seat();
    let lead = plan.seat_lead(seat);
    let item = match next.unit() {
        Some(unit) => {
            sqlx::query_scalar::<_, i64>("SELECT id FROM work_items WHERE run_id=$1 AND unit=$2")
                .bind(id)
                .bind(unit as i32)
                .fetch_optional(&mut **tx)
                .await?
        }
        None => None,
    };
    // The step's model is chosen when it starts (operator pick, planner
    // pick, preset and fallback). Until then the seat's pick or preset
    // stands in, for the scheduler's per-CLI count.
    sqlx::query(
        "INSERT INTO runs(kind,prompt,dev,verify,machine_id,environment_revision,
            named_checks,packs,pack_versions,revit_year,parent_run,step,step_round,item_id,seat,opening,
            provider,model,effort)
         SELECT 'step',$2,e.dev,e.verify,e.machine_id,e.environment_revision,
            e.named_checks,e.packs,e.pack_versions,e.revit_year,e.id,$3,$4,$5,$6,$7,
            coalesce(o.provider,$8,e.provider),
            CASE WHEN o.provider IS NOT NULL THEN o.model WHEN $8::text IS NOT NULL THEN $9 ELSE e.model END,
            CASE WHEN o.provider IS NOT NULL THEN o.effort WHEN $8::text IS NOT NULL THEN $10 ELSE e.effort END
         FROM runs e LEFT JOIN LATERAL (
             SELECT provider,model,effort FROM route_overrides
             WHERE role=$6 AND ((run_id=e.id AND (unit IS NULL OR unit=$11)) OR (run_id=e.sprint_run
                AND (unit IS NULL OR unit=(SELECT i.unit FROM work_items i WHERE i.id=e.sprint_item))))
             ORDER BY set_by='operator' DESC,unit IS NULL,created_at DESC,id DESC LIMIT 1
         ) o ON true
         WHERE e.id=$1",
    )
    .bind(id)
    .bind(next.label())
    .bind(next.kind())
    .bind(next.round().map(|r| r as i32))
    .bind(item)
    .bind(seat)
    .bind(opening)
    .bind(lead.as_ref().map(|l| &l.provider))
    .bind(lead.as_ref().and_then(|l| l.model.as_ref()))
    .bind(lead.as_ref().and_then(|l| l.effort.as_ref()))
    .bind(next.unit().map(|u| u as i32))
    .execute(&mut **tx)
    .await?;
    Ok(())
}
