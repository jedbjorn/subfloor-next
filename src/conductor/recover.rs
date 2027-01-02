//! After a restart, conducted work picks up where it stopped. A step that
//! was running goes back in the queue, counted as restarted, so its next
//! turn starts with a note to inspect the worktree and continue: an editing
//! step keeps its edits on disk and resumes the native session it was
//! given, a read-only step (plan, review, conclusion) runs again as the same
//! round, and a host check runs again after checking what it already did.
//! The envelope stays running; a sprint waiting on a person (a review
//! check-in, a usage limit, a question) is not running and is left as it is.
//! Single turns go on the same way (src/resume.rs).
use crate::App;
use anyhow::Result;
use uuid::Uuid;

pub(crate) const RESTARTED: &str =
    "The server restarted during this step. It resumes from the worktree.";

const STOPPED: &str =
    "Stopped: the server went down three times in a row during this step. Its edits are kept.";

/// Run before the single turns are put back.
pub(crate) async fn recover(app: &App) -> Result<()> {
    let mut tx = app.db.begin().await?;
    // Work that was running as one turn before this version has no steps to
    // resume: it ends as an interrupted turn did.
    let interrupted: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE runs e SET status=CASE WHEN cancel_requested THEN 'cancelled' ELSE 'blocked' END,
            interrupted=true,finished_at=now(),
            progress='The host stopped during this turn. Inspect the worktree before retrying.'
         WHERE e.conducted AND e.status='running'
           AND NOT EXISTS (SELECT FROM runs s WHERE s.parent_run=e.id) RETURNING id",
    )
    .fetch_all(&mut *tx)
    .await?;
    // Keep only messages that never reached dispatch. IDs are local to
    // their run. A second turn can legitimately use the same retry key.
    let waiting: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT i.run_id,i.id FROM run_inputs i JOIN runs r ON r.id=i.run_id
         WHERE r.conducted AND r.status='running' AND NOT r.cancel_requested AND i.status='pending'",
    )
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runs SET input_open=false,commands_open=false,progress=$1,
            box_waits='{}',machine_wait_since=NULL
         WHERE conducted AND status='running' AND NOT cancel_requested",
    )
    .bind(RESTARTED)
    .execute(&mut *tx)
    .await?;
    let (runs, inputs): (Vec<_>, Vec<_>) = waiting.into_iter().unzip();
    sqlx::query(
        "UPDATE run_inputs i SET status='pending' FROM unnest($1::uuid[],$2::uuid[]) AS w(run_id,id)
         WHERE i.run_id=w.run_id AND i.id=w.id AND i.status='missed'",
    )
        .bind(runs)
        .bind(inputs)
        .execute(&mut *tx)
        .await?;
    // A step that keeps taking the server down ends the work with it.
    let stopped: Vec<Uuid> = sqlx::query_scalar(
        "WITH cut AS (
            SELECT x.id,x.parent_run,a.* FROM runs x,after_restart(x.crashes,x.started_at,x.cancel_requested) a
            WHERE x.parent_run IS NOT NULL AND x.status='running' AND NOT x.cancel_requested
         ), work AS (
            UPDATE runs e SET status='blocked',finished_at=now(),interrupted=true,
               progress=CASE WHEN e.id IN (SELECT parent_run FROM cut WHERE verdict='stopped') THEN $2 ELSE $3 END
            WHERE NOT e.cancel_requested AND e.status IN ('queued','running')
              AND (e.id IN (SELECT parent_run FROM cut WHERE verdict='stopped')
                OR EXISTS(SELECT FROM runs s WHERE s.parent_run=e.id AND s.status='running' AND s.cancel_requested))
            RETURNING id
         ), steps AS (
         UPDATE runs r SET crashes=cut.crashes,restarts=restarts+1,held=NULL,
            status=CASE cut.verdict WHEN 'stopped' THEN 'blocked' ELSE 'queued' END,
            finished_at=CASE cut.verdict WHEN 'stopped' THEN now() END,
            interrupted=cut.verdict='stopped' OR interrupted,
            progress=CASE cut.verdict WHEN 'stopped' THEN $2 ELSE $1 END
         FROM cut WHERE cut.id=r.id RETURNING r.id) SELECT id FROM work",
    )
    .bind(RESTARTED)
    .bind(STOPPED)
    .bind(super::STEP_STOPPED)
    .fetch_all(&mut *tx)
    .await?;
    for run in interrupted.into_iter().chain(stopped) {
        super::stopped_card(&mut tx, run).await?;
    }
    // A cancel that never reached its step ends here, with its envelope.
    sqlx::query(
        "UPDATE runs SET status='cancelled',progress='Cancelled',finished_at=now(),interrupted=true
         WHERE parent_run IS NOT NULL AND status IN ('queued','running') AND cancel_requested",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runs e SET status='cancelled',progress='Cancelled',finished_at=now(),interrupted=true
         WHERE e.conducted AND e.status IN ('queued','running') AND e.cancel_requested",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
