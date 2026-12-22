//! After a restart, conducted work picks up where it stopped. A step that
//! was running goes back in the queue, counted as restarted, so its next
//! turn starts with a note to inspect the worktree and continue: an editing
//! step keeps its edits on disk and resumes the native session it was
//! given, a read-only step (plan, review, conclusion) runs again as the same
//! round, and a host check runs again after checking what it already did.
//! The envelope stays running; a sprint waiting on a person (a review
//! check-in, a usage limit, a question) is not running and is left as it is.
//! Ordinary chat turns keep `jobs::recover`'s behaviour.
use crate::App;
use anyhow::Result;

pub(crate) const RESTARTED: &str =
    "The server restarted during this step. It resumes from the worktree.";

/// Run before `jobs::recover`, which ends every other running turn.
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
    // A live input or question of the interrupted step is closed; nothing is
    // replayed to the next turn.
    sqlx::query(
        "UPDATE runs SET input_open=false,progress=$1
         WHERE conducted AND status='running' AND NOT cancel_requested",
    )
    .bind(RESTARTED)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runs SET status='queued',restarts=restarts+1,lane=NULL,held=NULL,progress=$1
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
