//! How a release came out, for the chat that started it. Nobody waits for it
//! in a turn. One that stopped or needs a person starts a turn there. One that
//! is published asks nothing of the agent: the chat's next turn is told. What
//! a person stopped is no news.
use super::{ROW, Row};
use crate::{
    App,
    api::Turn,
    changes::{About, What},
    models::Selection,
};
use anyhow::Result;
use sqlx::PgExecutor;
use uuid::Uuid;

/// What the turn it starts is asked. What came of the release is above it.
const ENDED: &str = "The release this chat started is not published: see above. If it stopped, find the cause and tell the person in a line or two what it is and what you suggest. If it waits for a person, say what they have to settle. Start another try or a fix only where their request covers it.";

/// What a starting turn of this chat reads, once.
pub(crate) async fn news(app: &App, run: Uuid, again: bool) -> sqlx::Result<String> {
    let taken = sqlx::query_as::<_, (Uuid, String)>(
        "UPDATE releases v SET news='waits',told_run=r.id FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 AND v.conversation_id=c.id AND v.project_id=c.project_id AND v.news IS NOT NULL
           AND unheard(v.told_run,$1,$2)
         RETURNING v.id,c.owner_login",
    )
    .bind(run)
    .bind(again)
    .fetch_all(&app.db)
    .await?;
    let mut text = String::new();
    for (id, login) in taken {
        let row: Option<Row> = sqlx::query_as(&format!("{ROW} WHERE v.id=$2"))
            .bind(login)
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
        if let Some(row) = row {
            text += &row.told();
        }
    }
    Ok(text)
}

impl Row {
    fn told(&self) -> String {
        let version = &self.version;
        if self.status == "published" {
            let at = self.url.as_deref().unwrap_or_default();
            return format!("\nRelease {version} is published. {at}\n");
        }
        let how = if self.status == "held" {
            "waits for a person"
        } else {
            "stopped"
        };
        format!(
            "\nRelease {version} {how}: {} sc release status {version} has the details, sc release log {version} the log.\n",
            self.line()
        )
    }
}

/// The agent read it itself (`sc release status` or `wait`).
pub(super) async fn read(db: impl PgExecutor<'_>, id: Uuid, chat: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE releases SET news=NULL WHERE id=$1 AND conversation_id=$2 AND news IS NOT NULL",
    )
    .bind(id)
    .bind(chat)
    .execute(db)
    .await
    .map(drop)
}

/// It starts no turn: the chat's next one is told.
pub(crate) async fn waits(app: &App, id: Uuid) -> sqlx::Result<()> {
    wait(&app.db, id).await
}

async fn wait(db: impl PgExecutor<'_>, id: Uuid) -> sqlx::Result<()> {
    sqlx::query("UPDATE releases SET news='waits' WHERE id=$1 AND news='wakes'")
        .bind(id)
        .execute(db)
        .await
        .map(drop)
}

/// A turn for it in its chat, if that is free (`crate::inbox`).
pub(crate) async fn wake(app: &App, id: Uuid) -> Result<bool> {
    let mut tx = app.db.begin().await?;
    let Some((chat, project, login, last, workload, build, goes_on)) =
        sqlx::query_as::<_, (Uuid, Uuid, String, Uuid, Option<String>, bool, bool)>(
            "SELECT c.id,c.project_id,c.owner_login,l.id,l.workload,l.kind='build' AND l.delivery IS NULL,
                l.status IN ('complete','verified','failed') AND NOT l.cancel_requested AND l.resume_at IS NULL
             FROM releases v JOIN conversations c ON c.id=v.conversation_id
             JOIN LATERAL (SELECT * FROM runs WHERE conversation_id=c.id AND live_drive IS NULL AND parent_run IS NULL
                 ORDER BY created_at DESC,id DESC LIMIT 1) l ON true
             WHERE v.id=$1 AND v.news='wakes' AND NOT EXISTS(SELECT FROM runs b
                 WHERE b.conversation_id=c.id AND b.status IN ('queued','running'))
             FOR UPDATE OF v,c SKIP LOCKED",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(false);
    };
    wait(&mut *tx, id).await?;
    // As with jobs: a chat that waits for the person, or was stopped, is told
    // with its next turn.
    if goes_on && !crate::background::going_round(&mut tx, chat).await? {
        let turn = |kind: &str| {
            let workload = workload.clone().unwrap_or_else(|| "medium".into());
            let selection = Selection::continuing(workload, last);
            Turn::follow_up(chat, kind.into(), ENDED.into(), selection)
        };
        let run = crate::inbox::queue(app, &mut tx, (project, &login), build, turn).await?;
        // Its own jobs bring their results back, as in any work that goes on.
        // The words are the server's, not the person's.
        sqlx::query("UPDATE runs SET release_news=$2,job_follow_up=true,unspoken=true WHERE id=$1")
            .bind(run)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    app.changed_in(What::of(chat).on(About::Queue));
    Ok(true)
}
