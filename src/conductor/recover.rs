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
    sqlx::query(
        "UPDATE runs e SET status=CASE WHEN cancel_requested THEN 'cancelled' ELSE 'blocked' END,
            interrupted=true,finished_at=now(),
            progress='The host stopped during this turn. Inspect the worktree before retrying.'
         WHERE e.conducted AND e.status='running'
           AND NOT EXISTS (SELECT FROM runs s WHERE s.parent_run=e.id)",
    )
    .execute(&mut *tx)
    .await?;
    // A live question of the interrupted step is closed. An update that was
    // not delivered yet reaches the step when it goes on.
    let waiting: Vec<Uuid> = sqlx::query_scalar(
        "SELECT i.id FROM run_inputs i JOIN runs r ON r.id=i.run_id
         WHERE r.conducted AND r.status='running' AND NOT r.cancel_requested AND i.status IN ('pending','sending')",
    )
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runs SET input_open=false,progress=$1
         WHERE conducted AND status='running' AND NOT cancel_requested",
    )
    .bind(RESTARTED)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE run_inputs SET status='pending' WHERE id=ANY($1)")
        .bind(waiting)
        .execute(&mut *tx)
        .await?;
    // A step that keeps taking the server down ends the work.
    let stopped: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE runs SET status='blocked',crashes=next_crash(crashes,started_at),restarts=restarts+1,
            finished_at=now(),interrupted=true,progress=$2
         WHERE parent_run IS NOT NULL AND status='running' AND NOT cancel_requested
           AND next_crash(crashes,started_at)>=$1 RETURNING parent_run",
    )
    .bind(crate::resume::MOST)
    .bind(STOPPED)
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runs SET status='blocked',finished_at=now(),interrupted=true,progress=$2
         WHERE id=ANY($1) AND status IN ('queued','running')",
    )
    .bind(stopped)
    .bind(STOPPED)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runs SET status='queued',crashes=next_crash(crashes,started_at),restarts=restarts+1,
            lane=NULL,held=NULL,progress=$1
         WHERE parent_run IS NOT NULL AND status='running' AND NOT cancel_requested",
    )
    .bind(RESTARTED)
    .execute(&mut *tx)
    .await?;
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
