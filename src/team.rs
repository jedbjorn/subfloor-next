//! A project's team: Solo, Small team or Large team, and the seats each mode
//! gives (migration 0065). A seat is a numbered lane of PLN, DEV or REV, such
//! as DEV 2. Changing the mode opens lanes or drains them. A draining lane
//! takes no new turns and closes once nothing runs on it. A mode change never
//! cancels work and never deletes a chat. The selected seat stays with its
//! chat. An unassigned chat gets its number at first admission.
use crate::{Api, App, api::access, auth::Operator, bad, conflict, denied, missing};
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

/// Actual turns only. A conducted envelope holds no agent, and a queued
/// step is a wait, even if its parent is running. A different member's
/// private assignments never supply a title, chat, queue count or stage.
pub(crate) async fn work(db: &sqlx::PgPool, project: Option<Uuid>, login: &str) -> Api<Vec<Value>> {
    Ok(sqlx::query_scalar(
        "WITH assigned AS (
            SELECT coalesce(r.seat,c.role) AS role,
                CASE WHEN r.status='running' THEN r.lane ELSE assignment_lane(r,e,c) END AS lane,
                CASE WHEN r.status='blocked' OR (r.status='queued' AND r.parent_run IS NOT NULL AND work_on_hold(e))
                     THEN 'paused' ELSE r.status END AS state,
                e.created_at,e.id,c.id AS conversation_id,c.title,e.kind,r.step AS stage
            FROM runs r JOIN runs e ON e.id=coalesce(r.parent_run,r.id)
            JOIN conversations c ON c.id=e.conversation_id
            JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
            WHERE c.project_id=$1 AND c.owner_login=$2 AND c.role<>'OPS'
              AND NOT r.conducted AND (r.status IN ('queued','running') OR
                (r.status='blocked' AND r.resume_at IS NOT NULL))
              AND (r.status='running' OR NOT r.cancel_requested)
        ), items AS (
            SELECT role,lane,state,created_at,id,jsonb_build_object('id',id,'conversation_id',conversation_id,
                   'title',title,'kind',kind,'stage',stage,
                   'subagents',CASE WHEN state='running' THEN (
                       SELECT nullif(running,0) FROM subagent_activity WHERE work_id=assigned.id) END) AS detail
            FROM assigned WHERE lane IS NOT NULL OR role='ADM'
        )
        SELECT jsonb_strip_nulls(jsonb_build_object('role',role,'lane',lane,
            'queued',count(*) FILTER(WHERE state='queued'),
            'paused',count(*) FILTER(WHERE state='paused'),
            'work',(array_agg(detail ORDER BY created_at,id) FILTER(WHERE state='running'))[1],
            'next',(array_agg(detail ORDER BY created_at,id) FILTER(WHERE state='queued'))[1]))
        FROM items GROUP BY role,lane"
    ).bind(project).bind(login).fetch_all(db).await?)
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
        app.private_changed(&login);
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
    app.changed();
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
