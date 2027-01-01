//! One inbox per chat: everything an agent has to hear comes to it in one way.
//! Each kind of news keeps its own table and its own words: the person's
//! answers (`questions::answers`), messages of other roles (`messages`),
//! results of jobs (`background`) and the end of a release (`releases`).
//! Here is what they share:
//!
//! - What may start a turn is listed once, in the view `waking_news`.
//! - A chat that is free gets one turn for all of it. It is started for the
//!   first kind there, which also settles what that turn may do, and reads
//!   the rest. While a turn runs news waits for its end, except an answer to
//!   a turn that takes input: that one goes right in.
//! - Every turn reads what its chat has not heard (`read`) and is the receipt
//!   for it. By one rule (`unheard` in the database) news is open again when
//!   that turn ended before its agent began, so nothing is lost; what a
//!   session heard is not said to it again.
//! - A start that fails is tried again, each time after a longer wait, and
//!   ends with the next turn being told (`resume::later`).
use crate::{App, api::Turn, changes::What};
use anyhow::{Result, anyhow};
use sqlx::{Postgres, Transaction};
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;

static DUE: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Something was saved for an agent: look now.
pub(crate) fn wake_soon() {
    DUE.notify_one();
}

pub async fn worker(app: App, mut shutdown: watch::Receiver<bool>) {
    let mut events = app.events.subscribe();
    while !*shutdown.borrow() {
        if let Err(e) = deliver(&app).await {
            eprintln!("News for the chats waits for the next try: {e:#}");
        }
        tokio::select! {
            _ = shutdown.changed() => break,
            _ = DUE.notified() => {}
            _ = events.recv() => {}
            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
        }
    }
}

/// Start one turn in every free chat that has news.
pub(crate) async fn deliver(app: &App) -> Result<bool> {
    // One that fails keeps no other kind back.
    if let Err(e) = crate::questions::live(app).await {
        eprintln!("Could not bring an answer to a running turn: {e:#}");
    }
    let due = sqlx::query_as::<_, (String, Uuid)>(
        "SELECT kind,id FROM (
            SELECT DISTINCT ON (coalesce(n.chat,n.id)) n.kind,n.id,n.created_at FROM waking_news n
            WHERE n.chat IS NULL OR NOT EXISTS(SELECT FROM runs b WHERE b.conversation_id=n.chat
                AND b.status IN ('queued','running'))
            ORDER BY coalesce(n.chat,n.id),n.rank,n.created_at) first
         ORDER BY created_at LIMIT 100",
    )
    .fetch_all(&app.db)
    .await?;
    let mut started = false;
    for (kind, id) in due {
        let one = match kind.as_str() {
            "answer" => crate::questions::wake(app, id).await,
            "jobs" => crate::background::continue_chat(app, id).await,
            "release" => crate::releases::wake(app, id).await,
            _ => crate::messages::wake(app, id).await,
        };
        match one {
            Ok(done) => started |= done,
            Err(e) => {
                eprintln!("Could not start a turn for news ({kind}): {e:#}");
                match kind.as_str() {
                    // The person's own words are never given up.
                    "answer" => {
                        crate::resume::later(&app.db, "question_answers", id, None, None).await?;
                    }
                    "release" => crate::releases::waits(app, id).await?,
                    "message" => crate::messages::failed(app, id).await?,
                    _ => {}
                }
            }
        }
    }
    if started {
        crate::scheduler::wake();
    }
    Ok(started)
}

/// What the chat of a starting turn has not heard yet. `again`: its agent has
/// no session that heard what this same turn read before it was cut off.
pub(crate) async fn read(app: &App, run: Uuid, again: bool) -> Result<String> {
    let (mut text, messages) = crate::messages::inbox(app, run, again).await?;
    let mut rest = crate::releases::news(app, run, again).await?;
    rest += &crate::questions::read(app, run, again).await?;
    // Messages say it for more chats than this one.
    if let Some(what) = messages.or((!rest.is_empty()).then(|| What::of(run))) {
        app.changed_in(what);
    }
    text += &rest;
    Ok(text)
}

/// Queue a turn that goes on in a chat: as a Build where the chat's own Build
/// goes on, and as an Ask otherwise, or when new Builds are paused.
pub(crate) async fn queue(
    app: &App,
    tx: &mut Transaction<'_, Postgres>,
    (project, login): (Uuid, &str),
    build: bool,
    turn: impl Fn(&str) -> Turn,
) -> Result<Uuid> {
    let run = Uuid::new_v4();
    if build {
        let mut point = sqlx::Acquire::begin(&mut **tx).await?;
        let queued = crate::api::enqueue(app, &mut point, project, login, turn("build"), run).await;
        if queued.is_ok() {
            point.commit().await?;
            return Ok(run);
        }
        point.rollback().await?;
    }
    let _ = crate::api::enqueue(app, tx, project, login, turn("ask"), run)
        .await
        .map_err(|e| anyhow!(e.1))?;
    Ok(run)
}

#[cfg(test)]
mod tests;
