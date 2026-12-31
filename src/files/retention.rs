//! A close is a change to the transcript and its sent files. It never
//! acknowledges a result, runs a handoff, or retires a session or worktree.
use super::{
    Actor, Api, App, Extension, Operator, Path, Postgres, State, Transaction, Uuid, conflict,
};
use crate::Change;
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::watch;

/// A new turn also locks the conversation. Recheck in a separate statement
/// after taking that lock so that a turn which won the race keeps its files.
/// The caller commits both changes before removing anything from the disk.
async fn mark_closed(
    tx: &mut Transaction<'_, Postgres>,
    chat: Uuid,
    automatic: bool,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE conversations SET closed_at=coalesce(closed_at,now()),auto_close=$2 WHERE id=$1",
    )
    .bind(chat)
    .bind(automatic)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn delete_files(tx: &mut Transaction<'_, Postgres>, chat: Uuid) -> sqlx::Result<Vec<Uuid>> {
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
    manual(&app, &login, Some(chat), None).await
}

/// The inline button answers one particular offer. A stale click must
/// never close a newer turn or delete its attachments.
pub(crate) async fn close_offer(app: &App, login: &str, run: Uuid) -> Api {
    manual(app, login, None, Some(run)).await
}

async fn manual(app: &App, login: &str, chat: Option<Uuid>, run: Option<Uuid>) -> Api {
    let mut tx = app.db.begin().await?;
    let (chat, ops) = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT c.id,c.role='OPS' FROM conversations c
         WHERE c.id=coalesce($1,(SELECT conversation_id FROM runs WHERE id=$3))
           AND c.owner_login=$2 AND (c.role<>'OPS' OR $3 IS NOT NULL)
           AND (c.project_id IS NULL OR EXISTS(
               SELECT FROM members m WHERE m.project_id=c.project_id AND m.login=$2))
         FOR UPDATE OF c",
    )
    .bind(chat)
    .bind(login)
    .bind(run)
    .fetch_one(&mut *tx)
    .await?;
    // Remove only the timer. The ordinary in-use guard still protects
    // other work, and a second Close chat must still keep the files.
    let paused = sqlx::query(
        "UPDATE runs SET status=status,resume_at=NULL,
            limited=(limited-'offer')||jsonb_build_object('choice','close'),
            progress='Paused at a usage limit. Send a message to continue.'
         WHERE id=(SELECT id FROM runs WHERE conversation_id=$1 AND (live_drive IS NULL OR id=$2) ORDER BY created_at DESC,id DESC LIMIT 1)
           AND ($2::uuid IS NULL OR id=$2) AND status='blocked' AND NOT cancel_requested
           AND delivery IS NULL AND ((resume_at IS NOT NULL AND limited->>'offer' IS NOT NULL)
               OR ($2 IS NULL AND limited->>'choice'='close'))",
    )
    .bind(chat)
    .bind(run)
    .execute(&mut *tx)
    .await?
    .rows_affected() == 1;
    if run.is_some() && !paused {
        return Err(conflict(
            "This turn is no longer paused. Check the latest turn.",
        ));
    }
    if sqlx::query_scalar::<_, bool>("SELECT chat_in_use($1)")
        .bind(chat)
        .fetch_one(&mut *tx)
        .await?
    {
        return Err(conflict("A turn is still at work. Stop it first."));
    }
    if !ops {
        mark_closed(&mut tx, chat, false).await?;
    }
    let gone = if paused {
        Vec::new()
    } else {
        delete_files(&mut tx, chat).await?
    };
    tx.commit().await?;
    app.private_changed(login);
    purge(app, gone).await?;
    crate::api::ok()
}

/// Check all facts again under lock. A stale candidate never changes a
/// manual close or an intervening submission.
async fn settle(app: &App, changed: &mut BTreeSet<String>) -> sqlx::Result<()> {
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
        mark_closed(&mut tx, chat, true).await?;
        let gone = delete_files(&mut tx, chat).await?;
        tx.commit().await?;
        changed.insert(login);
        purge(app, gone).await?;
    }
    Ok(())
}

async fn purge(app: &App, ids: Vec<Uuid>) -> sqlx::Result<Vec<String>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let removed = super::unlink(app, ids).await;
    sqlx::query_scalar(
        "UPDATE chat_files SET bytes=0,purged_at=now() WHERE id=ANY($1) AND purged_at IS NULL
         RETURNING owner_login",
    )
    .bind(removed)
    .fetch_all(&app.db)
    .await
}

/// Redlines can have ended with a spec. Retry these and any unlink that
/// was interrupted after a close, including previews and PDF text.
async fn retry(app: &App, changed: &mut BTreeSet<String>) -> sqlx::Result<()> {
    let gone = sqlx::query_scalar(
        "SELECT id FROM chat_files WHERE deleted_at IS NOT NULL AND purged_at IS NULL",
    )
    .fetch_all(&app.db)
    .await?;
    // A failed unlink will be retried on the timer. Announcing it as a
    // change would wake this worker and all open workspaces again.
    changed.extend(purge(app, gone).await?);
    Ok(())
}

/// Run on state changes, coalescing bursts. The periodic retry covers
/// missed notifications and filesystem failures. Chat age plays no part.
pub(crate) async fn worker(app: App, mut stop: watch::Receiver<bool>) {
    let mut changes = app.events.subscribe();
    while !*stop.borrow() {
        let mut changed = BTreeSet::new();
        if let Err(e) = retry(&app, &mut changed).await {
            eprintln!("Could not remove deleted chat files: {e}");
        }
        if let Err(e) = settle(&app, &mut changed).await {
            eprintln!("Could not check finished chats: {e}");
        }
        // One private refresh per owner for all committed changes in the
        // batch, even when a later chat or file could not be processed.
        for login in changed {
            app.private_changed(&login);
        }
        let state_changed = async {
            // Text fragments cannot change a chat's eligibility.
            while matches!(changes.recv().await, Ok(Change::Activity(_))) {}
        };
        tokio::select! {
            _ = stop.changed() => break,
            _ = state_changed => {
                tokio::time::sleep(Duration::from_millis(300)).await;
                changes = app.events.subscribe();
            },
            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
        }
    }
}
