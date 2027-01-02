//! One step's turn: run it with its envelope's assignment, record how it
//! ended on its own row, and let the conductor queue what comes next.
use super::Step;
use crate::{
    App,
    changes::{About, What},
};
use futures_util::FutureExt;
use tokio::sync::watch;
use uuid::Uuid;

/// The scheduler spawns this for each admitted step.
pub(crate) async fn turn(app: &App, id: Uuid, parent: Uuid, mut shutdown: watch::Receiver<bool>) {
    app.changed_in(What::of(id).on(About::Queue));
    let step = match Step::load(app, id).await {
        Ok(Some(step)) => step,
        Ok(None) => return,
        Err(error) => {
            ended(app, id, parent, Err(error), false).await;
            return;
        }
    };
    let awake = crate::resume::Awake::now();
    let task =
        std::panic::AssertUnwindSafe(crate::jobs::execute_step(app, &step, shutdown.clone()))
            .catch_unwind()
            .map(|result| {
                result.unwrap_or_else(|_| Err(anyhow::anyhow!("The step stopped unexpectedly.")))
            });
    // No clock bounds conducted work as a whole: each step has its own
    // guard. A host shutdown leaves the step running in its row, so the
    // next start queues it again to resume (`recover`).
    let outcome = tokio::select! {
        biased;
        _ = shutdown.changed() => None,
        result = task => Some(result),
    };
    let Some(result) = outcome else {
        return;
    };
    let stopping = *shutdown.borrow();
    if stopping && result.is_err() {
        return;
    }
    if let Err(error) = &result
        && error.is::<crate::runner::dev::MachineBusy>()
        && super::retry_step(app, parent, id, &error.to_string(), true).await.unwrap_or(false)
    {
        app.changed_in(What::around(id).on(About::Queue));
        return;
    }
    // The provider's connection did not outlive the computer's sleep.
    if result.is_err()
        && awake.slept()
        && crate::resume::after_sleep(app, id).await.unwrap_or(false)
    {
        app.changed_in(What::of(id).on(About::Queue));
        return;
    }
    if let Err(error) = &result {
        let why = if error.is::<crate::delivery::CleanUpCandidate>() {
            Some("DEV will try again to remove the key from the local changes.".into())
        } else if matches!(step.next, crate::delivery::Next::Sync) {
            Some(format!("Sync will try again. {}", super::reason(error)))
        } else {
            None
        };
        if let Some(why) = why
            && super::retry_step(app, parent, id, &why, false)
                .await
                .unwrap_or(false)
        {
            app.changed_in(What::around(id).on(About::Queue));
            return;
        }
    }
    ended(app, id, parent, result, stopping).await;
}

/// Record the step's end, close the envelope on a failure or a cancel, and
/// queue the next step, together.
async fn ended(app: &App, id: Uuid, parent: Uuid, result: anyhow::Result<()>, stopping: bool) {
    let message = result.err().map(|e| {
        crate::vault::scrub::scrub_owned(format!("{e:#}").replace('\0', ""))
            .chars()
            .take(2048)
            .collect::<String>()
    });
    let ending = super::Ended {
        step: id,
        error: message.as_deref(),
        stopping,
    };
    if let Err(e) = super::advance_after(app, parent, Some(ending)).await {
        eprintln!("Could not finish step {id} of {parent}: {e:#}");
    }
    // Maintenance hears once, when its work has ended.
    if !stopping
        && sqlx::query_scalar::<_, bool>(
            "SELECT r.status NOT IN ('queued','running') AND EXISTS(SELECT FROM maintenance_attempts a
                 WHERE a.run_id=r.id AND a.notify_revision IS NOT NULL)
             FROM runs r WHERE r.id=$1",
        )
        .bind(parent)
        .fetch_one(&app.db)
        .await
        .unwrap_or(false)
    {
        crate::maintenance::notify::finished(app, parent);
    }
    // The end of a step can also end or start other units.
    app.changed_in(What::around(id).on(About::Queue));
}
