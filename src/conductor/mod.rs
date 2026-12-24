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
mod steps;

pub(crate) use steps::turn;

use crate::{App, delivery::Next};
use anyhow::Result;
use sqlx::types::Json;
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

/// Envelopes that need a step: launched, resumed by the operator or a
/// reset, or whose last step just ended. Each moves on in its own
/// transaction; one that cannot is reported and retried on the next pass.
pub(crate) async fn advance(app: &App) -> Result<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        // A sprint whose units run side by side waits for them: `parallel`
        // says when it goes on. So does `merging` for approved work.
        "SELECT e.id FROM runs e WHERE e.conducted AND e.status IN ('queued','running')
           AND (e.status='queued' OR e.cancel_requested
                OR (e.delivery->>'parallel' IS NULL AND e.delivery->>'stage'<>'merging'))
           AND NOT EXISTS (SELECT FROM runs s WHERE s.parent_run=e.id AND s.status IN ('queued','running'))
         ORDER BY e.created_at,e.id",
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

/// How a step's turn ended, recorded with what comes next.
pub(crate) struct Ended<'a> {
    pub step: Uuid,
    /// The error that ended the step, and with it the work.
    pub error: Option<&'a str>,
    /// The host was stopping.
    pub stopping: bool,
}

/// Queue the next step of one envelope, if it needs one now.
pub(crate) async fn advance_one(app: &App, id: Uuid) -> Result<bool> {
    advance_after(app, id, None).await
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
    if let Some(ended) = &ended {
        sqlx::query(
            "UPDATE runs s SET finished_at=now(),
                status=CASE WHEN s.cancel_requested THEN 'cancelled' WHEN $2::text IS NULL THEN 'complete' ELSE 'failed' END,
                progress=CASE WHEN s.cancel_requested THEN 'Cancelled' ELSE coalesce($2,'Done') END
             WHERE s.id=$1 AND s.parent_run=$3 AND s.status='running'",
        )
        .bind(ended.step)
        .bind(ended.error)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if let Some(error) = ended.error {
            let report = !cancel && plan.as_ref().is_some_and(|p| p.side_by_side());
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
            app.private_changed(&login);
        }
        // Its sprint may have something to launch, merge or conclude.
        if unit {
            parallel::wake();
        }
        anyhow::Ok(changed)
    };
    let status = if ended.as_ref().is_some_and(|e| e.error.is_some()) {
        sqlx::query_scalar::<_, String>("SELECT status FROM runs WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?
    } else {
        status
    };
    let open = conducted && matches!(status.as_str(), "queued" | "running");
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
    let mut plan = plan.0;
    if let Some(units) = items::load(&mut *tx, id).await? {
        plan.set_units(units);
    }
    // Started or resumed: the envelope stays queued until its first step is
    // admitted (`progress::claim`), then runs until it concludes or waits on
    // a person, holding no turn and no seat of its own.
    let opening = status == "queued";
    let next = plan.next();
    if next.is_none() && (plan.side_by_side() || plan.merging()) {
        return finish(tx, ended.is_some()).await;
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
        .fetch_optional(&mut *tx)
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
        .execute(&mut *tx)
        .await?;
        return finish(tx, true).await;
    };
    enqueue(&mut tx, id, &plan, &next, opening).await?;
    finish(tx, true).await?;
    crate::scheduler::wake();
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
