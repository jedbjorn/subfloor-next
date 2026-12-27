//! A close is a change to the transcript and its sent files. It never
//! acknowledges a result, runs a handoff, or retires a session or worktree.
use super::{
    Actor, Api, App, Extension, Operator, Path, Postgres, State, Transaction, Uuid, conflict,
};
use std::time::Duration;
use tokio::sync::watch;

/// A new turn also locks the conversation. Recheck in a separate statement
/// after taking that lock so that a turn which won the race keeps its files.
/// The caller commits both changes before removing anything from the disk.
async fn finish(
    tx: &mut Transaction<'_, Postgres>,
    chat: Uuid,
    automatic: bool,
) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query(
        "UPDATE conversations SET closed_at=coalesce(closed_at,now()),auto_close=$2 WHERE id=$1",
    )
    .bind(chat)
    .bind(automatic)
    .execute(&mut **tx)
    .await?;
    sqlx::query_scalar(
        "UPDATE chat_files SET deleted_at=now() WHERE conversation_id=$1
           AND deleted_at IS NULL AND spec_id IS NULL RETURNING id",
    )
    .bind(chat)
    .fetch_all(&mut **tx)
    .await
}

pub(super) async fn close(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(chat): Path<Uuid>,
) -> Api {
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "SELECT c.id FROM conversations c JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE c.id=$1 AND c.owner_login=$2 FOR UPDATE OF c",
    )
    .bind(chat)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    if sqlx::query_scalar::<_, bool>("SELECT chat_in_use($1)")
        .bind(chat)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(conflict("A turn is still at work. Stop it first."));
    }
    let gone = finish(&mut tx, chat, false).await?;
    tx.commit().await?;
    app.private_changed(&login);
    purge(&app, gone).await?;
    crate::api::ok()
}

/// Check all facts again under lock. A stale candidate never changes a
/// manual close or an intervening submission.
async fn settle(app: &App) -> sqlx::Result<()> {
    let candidates: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM conversations WHERE auto_close AND closed_at IS NULL
           AND chat_ready_to_close(id) ORDER BY id LIMIT 32",
    )
    .fetch_all(&app.db)
    .await?;
    for chat in candidates {
        let mut tx = app.db.begin().await?;
        let owner = sqlx::query_scalar::<_, String>(
            "SELECT owner_login FROM conversations WHERE id=$1 AND auto_close AND closed_at IS NULL
             FOR UPDATE SKIP LOCKED",
        )
        .bind(chat)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(login) = owner else { continue };
        if !sqlx::query_scalar::<_, bool>("SELECT chat_ready_to_close($1)")
            .bind(chat)
            .fetch_one(&mut *tx)
            .await?
        {
            continue;
        }
        let gone = finish(&mut tx, chat, true).await?;
        tx.commit().await?;
        app.private_changed(&login);
        purge(app, gone).await?;
    }
    Ok(())
}

async fn purge(app: &App, ids: Vec<Uuid>) -> sqlx::Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let removed = super::unlink(app, ids).await;
    sqlx::query(
        "UPDATE chat_files SET bytes=0,purged_at=now() WHERE id=ANY($1) AND purged_at IS NULL",
    )
    .bind(removed)
    .execute(&app.db)
    .await?;
    Ok(())
}

/// Redlines can have ended with a spec. Retry these and any unlink that
/// was interrupted after a close, including previews and PDF text.
async fn retry(app: &App) -> sqlx::Result<()> {
    let gone: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id,owner_login FROM chat_files WHERE deleted_at IS NOT NULL AND purged_at IS NULL",
    )
    .fetch_all(&app.db)
    .await?;
    if !gone.is_empty() {
        purge(app, gone.iter().map(|g| g.0).collect()).await?;
        let owners: std::collections::BTreeSet<_> = gone.into_iter().map(|g| g.1).collect();
        for login in owners {
            app.private_changed(&login);
        }
    }
    Ok(())
}

/// Run on state changes, coalescing bursts. The periodic retry covers
/// missed notifications and filesystem failures. Chat age plays no part.
pub(crate) async fn worker(app: App, mut stop: watch::Receiver<bool>) {
    let mut changes = app.events.subscribe();
    while !*stop.borrow() {
        if let Err(e) = retry(&app).await {
            eprintln!("Could not remove deleted chat files: {e}");
        }
        if let Err(e) = settle(&app).await {
            eprintln!("Could not check finished chats: {e}");
        }
        tokio::select! {
            _ = stop.changed() => break,
            _ = changes.recv() => {
                tokio::time::sleep(Duration::from_millis(300)).await;
                changes = app.events.subscribe();
            },
            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
        }
    }
}
