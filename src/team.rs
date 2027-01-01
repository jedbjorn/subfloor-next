//! A project's team: Solo, Small team or Large team, and the seats each mode
//! gives (migration 0065). A seat is a numbered lane of PLN, DEV or REV, such
//! as DEV 2. Changing the mode opens lanes or drains them. A draining lane
//! takes no new turns and closes once nothing runs on it. A mode change never
//! cancels work and never deletes a chat. The selected seat stays with its
//! chat. An unassigned chat gets its number at first admission.
use crate::{
    Api, App,
    api::access,
    auth::Operator,
    bad,
    changes::{About, What},
    conflict, denied, missing,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/team", get(show).post(set))
        .route("/api/conversations/{id}/current", post(enter))
        .route("/api/conversations/{id}/seen", post(seen))
        .route("/api/projects/{id}/history", get(crate::api::history_page))
}

/// A mode the project accepts. An empty mode is Solo.
pub(crate) fn mode(value: &str) -> Api<&'static str> {
    match value {
        "" | "solo" => Ok("solo"),
        "small" => Ok("small"),
        "large" => Ok("large"),
        _ => Err(bad("Choose Solo, Small team or Large team.")),
    }
}

/// The mode as a sentence names it.
pub(crate) fn name(mode: &str) -> &'static str {
    match mode {
        "small" => "small team",
        "large" => "large team",
        _ => "solo",
    }
}

/// Whether the mode is a team, with more seats and full sprints.
pub(crate) fn is_team(mode: &str) -> bool {
    mode != "solo"
}

/// Pin an explicit choice, or keep the assignment this chat already has.
/// With no choice and several candidates, let the scheduler assign a free
/// agent at admission. A host follow-up waits for its own seat to return.
pub(crate) async fn seat(
    tx: &mut Transaction<'_, Postgres>,
    conversation: Uuid,
    requested: Option<i32>,
    returning: bool,
) -> Api<()> {
    let (role, prior, open) = sqlx::query_as::<_, (String, Option<i32>, Vec<i32>)>(
        "SELECT c.role,c.lane,ARRAY(SELECT s.lane FROM project_seats s
            WHERE s.project_id=c.project_id AND s.role=c.role AND s.state='open' FOR SHARE)
         FROM conversations c WHERE c.id=$1 FOR NO KEY UPDATE",
    )
    .bind(conversation)
    .fetch_one(&mut **tx)
    .await?;
    if role == "ADM" {
        return if requested.is_some() {
            Err(bad("ADM has no numbered seats."))
        } else {
            Ok(())
        };
    }
    if prior.is_some() && requested.is_some() && requested != prior {
        return Err(conflict("The selected agent does not own this chat."));
    }
    let lane = prior.or(requested).or({
        if let [only] = open.as_slice() {
            Some(*only)
        } else {
            None
        }
    });
    if !returning && (open.is_empty() || lane.is_some_and(|n| !open.contains(&n))) {
        return Err(conflict(
            "This agent is unavailable. Choose an open agent to start new work.",
        ));
    }
    if prior.is_none() && lane.is_some() {
        sqlx::query("UPDATE conversations SET lane=$2 WHERE id=$1")
            .bind(conversation)
            .bind(lane)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// One private directory entry per history, including former and
/// unnumbered agents. A busy peer cannot push another agent off the page.
pub(crate) async fn histories(
    db: &sqlx::PgPool,
    project: Option<Uuid>,
    login: &str,
) -> Api<Vec<Value>> {
    Ok(sqlx::query_scalar(
        "WITH agents AS (
            SELECT role,coalesce(lane,0) AS n,count(*) AS total FROM conversations
            WHERE project_id=$1 AND owner_login=$2 AND role<>'OPS' AND agent_history_chat(conversations)
            GROUP BY role,coalesce(lane,0))
         SELECT jsonb_strip_nulls(jsonb_build_object('role',a.role,'lane',nullif(a.n,0),
            'total',a.total,'latest',latest.id,'current',h.conversation_id))
         FROM agents a JOIN members m ON m.project_id=$1 AND m.login=$2
         JOIN LATERAL (
            SELECT id FROM conversations WHERE project_id=$1 AND owner_login=$2 AND role<>'OPS'
               AND role=a.role AND coalesce(lane,0)=a.n AND agent_history_chat(conversations) ORDER BY updated_at DESC,id DESC LIMIT 1
         ) latest ON true
         LEFT JOIN current_chats h ON h.project_id=$1 AND h.login=$2 AND h.role=a.role AND h.lane=a.n
         ORDER BY a.role,a.n",
    ).bind(project).bind(login).fetch_all(db).await?)
}

/// All chats contribute to an agent, including those outside the recent page.
/// A different member's assignments never supply a title, count or stage.
pub(crate) async fn work(
    db: &sqlx::PgPool,
    project: Option<Uuid>,
    login: &str,
    chats: &[Uuid],
) -> Api<(Value, Value)> {
    Ok(
        sqlx::query_as(include_str!("api/conversation_activity.sql"))
            .bind(project)
            .bind(login)
            .bind(chats)
            .fetch_one(db)
            .await?,
    )
}

#[derive(Deserialize)]
pub(crate) struct Seen {
    pub(crate) results: Vec<Uuid>,
}

/// Acknowledge only exact receipt IDs in the person's own chat. Old tabs
/// can retry safely and cannot accidentally clear later deliveries.
pub(crate) async fn seen(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(body): Json<Seen>,
) -> Api {
    if body.results.is_empty() || body.results.len() > 100 {
        return Err(bad("Send between 1 and 100 visible results."));
    }
    let changed = sqlx::query_scalar::<_, bool>(
        "WITH owned AS (
            SELECT c.id,c.project_id FROM conversations c JOIN members m
                ON m.project_id=c.project_id AND m.login=c.owner_login
            WHERE c.id=$1 AND c.owner_login=$2 AND c.role<>'OPS' FOR SHARE OF m
         ), removed AS (
            DELETE FROM unseen_results u USING owned c
            WHERE u.owner_login=$2 AND u.conversation_id=c.id AND u.project_id=c.project_id
              AND u.id=ANY($3) RETURNING 1
         ) SELECT EXISTS(SELECT FROM removed) FROM owned",
    )
    .bind(id)
    .bind(&login)
    .bind(&body.results)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(missing)?;
    if changed {
        // The chat that launched a mini-sprint shows its result too.
        app.private_changed_in(&login, What::around(id).on(About::Work));
    }
    crate::api::ok()
}

/// Only a deliberate foreground entry writes this pointer.
async fn enter(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let changed = sqlx::query_scalar::<_,bool>(
        "WITH entry AS (
            SELECT c.project_id,m.login,c.role,c.lane,c.id FROM conversations c
            JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
            WHERE c.id=$1 AND c.owner_login=$2 AND c.role IN ('PLN','DEV','REV') AND c.lane IS NOT NULL
         ), saved AS (
            INSERT INTO current_chats SELECT * FROM entry
            ON CONFLICT (project_id,login,role,lane) DO UPDATE SET conversation_id=excluded.conversation_id
            WHERE current_chats.conversation_id<>excluded.conversation_id RETURNING 1
         ) SELECT EXISTS(SELECT FROM saved) FROM entry"
    ).bind(id).bind(&login).fetch_optional(&app.db).await?.ok_or_else(missing)?;
    if changed {
        app.private_changed_in(&login, What::around(id).on(About::Work));
    }
    Ok(Json(serde_json::json!({"ok":true})))
}

async fn roster<'e>(db: impl sqlx::PgExecutor<'e>, id: Uuid) -> Api<Value> {
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object('mode',mode,'seats',team_seats(id)) FROM projects WHERE id=$1",
    )
    .bind(id)
    .fetch_one(db)
    .await?)
}

async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    access(&app, id, &login, false).await?;
    Ok(Json(roster(&app.db, id).await?))
}

#[derive(Deserialize)]
struct Change {
    mode: String,
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(change): Json<Change>,
) -> Api {
    let mode = mode(&change.mode)?;
    access(&app, id, &login, true).await?;
    let mut tx = app.db.begin().await?;
    // The project lock waits for a turn being admitted, so a new turn never
    // takes a seat that this change drains.
    sqlx::query(
        "UPDATE projects p SET mode=$2 FROM members m
         WHERE p.id=$1 AND m.project_id=p.id AND m.login=$3 AND m.role='admin'",
    )
    .bind(id)
    .bind(mode)
    .bind(&login)
    .execute(&mut *tx)
    .await?
    .rows_affected()
    .eq(&1)
    .then_some(())
    .ok_or_else(denied)?;
    let value = roster(&mut *tx, id).await?;
    tx.commit().await?;
    app.changed_in(What::project(id));
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        assert!(matches!(mode(""), Ok("solo")));
        assert!(matches!(mode("large"), Ok("large")));
        assert!(mode("team").is_err() && mode("Small").is_err());
        assert!(is_team("small") && is_team("large") && !is_team("solo"));
    }
}
