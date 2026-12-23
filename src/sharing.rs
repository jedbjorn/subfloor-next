//! Membership changes access to a project in place. Invitations are never
//! memberships and cannot authorize reads, tool use or new assignments.
use crate::{
    Api, App,
    api::{access, text},
    auth::Operator,
    bad, conflict, denied,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/members", get(roster).post(member))
        .route("/api/invitations/{id}", post(respond))
}

pub async fn inbox(app: &App, login: &str) -> Api<Vec<Value>> {
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object('id',i.id,'name',p.name,'role',i.role,
            'invited_by',CASE WHEN i.invited_by='local' THEN $2 ELSE i.invited_by END)
         FROM project_invitations i JOIN projects p ON p.id=i.project_id
         WHERE i.login=$1 ORDER BY i.invited_at DESC",
    )
    .bind(login)
    .bind(app.access().owner)
    .fetch_all(&app.db)
    .await?)
}

async fn roster(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
) -> Api {
    access(&app, project, &login, true).await?;
    let members = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('login',CASE WHEN login='local' THEN $2 ELSE login END,
           'owner',login='local','self',login=$3,'role',role,'pending',pending)
         FROM (SELECT login,role,false AS pending FROM members WHERE project_id=$1
           UNION ALL
           SELECT login,role,true FROM project_invitations WHERE project_id=$1) AS people
         ORDER BY login<>'local',pending,login",
    )
    .bind(project)
    .bind(app.access().owner)
    .bind(login)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        json!({"members":members,"host":app.access().address()}),
    ))
}

#[derive(Deserialize)]
struct Member {
    login: String,
    role: String,
}

async fn member(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Json(m): Json<Member>,
) -> Api {
    let mut tx = app.db.begin().await?;
    // Serialize roster edits, including a simultaneous accept/revoke.
    let admin = sqlx::query_scalar::<_, bool>(
        "SELECT m.role='admin' FROM projects p JOIN members m ON m.project_id=p.id
         WHERE p.id=$1 AND m.login=$2 FOR UPDATE OF p, m",
    )
    .bind(project)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    if !admin {
        return Err(denied());
    }
    if m.login.eq_ignore_ascii_case(&app.access().owner)
        || m.login == login
        || !text(&m.login, 255)?
            .split_once('@')
            .is_some_and(|(name, host)| !name.is_empty() && !host.is_empty() && !host.contains('@'))
        || m.login.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(bad("Enter another operator’s Tailscale login."));
    }
    let status = match m.role.as_str() {
        "admin" | "user" => {
            let changed =
                sqlx::query("UPDATE members SET role=$3 WHERE project_id=$1 AND login=$2")
                    .bind(project)
                    .bind(&m.login)
                    .bind(&m.role)
                    .execute(&mut *tx)
                    .await?;
            if changed.rows_affected() == 1 {
                "member"
            } else {
                sqlx::query("INSERT INTO operators(login) VALUES($1) ON CONFLICT DO NOTHING")
                    .bind(&m.login)
                    .execute(&mut *tx)
                    .await?;
                // Changing the requested role invalidates an older invitation.
                sqlx::query(
                    "INSERT INTO project_invitations(project_id,login,role,invited_by) VALUES($1,$2,$3,$4)
                     ON CONFLICT(project_id,login) DO UPDATE SET role=excluded.role,
                     invited_by=excluded.invited_by,invited_at=now(),id=gen_random_uuid()
                     WHERE project_invitations.role<>excluded.role",
                )
                .bind(project).bind(&m.login).bind(&m.role).bind(&login)
                .execute(&mut *tx).await?;
                "invited"
            }
        }
        "remove" => {
            sqlx::query("DELETE FROM project_invitations WHERE project_id=$1 AND login=$2")
                .bind(project)
                .bind(&m.login)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM members WHERE project_id=$1 AND login=$2")
                .bind(project)
                .bind(&m.login)
                .execute(&mut *tx)
                .await?;
            // End the old grant atomically. A quick re-invitation must never
            // resume earlier queued work, job wakes or live input.
            sqlx::query(
                "UPDATE runs r SET cancel_requested=true,
               status=CASE WHEN r.status='queued' THEN 'cancelled' ELSE 'running' END,
               progress=CASE WHEN r.status='queued' THEN 'Cancelled' ELSE 'Stopping…' END,
               finished_at=CASE WHEN r.status='queued' THEN now() END
               FROM conversations c WHERE r.conversation_id=c.id AND c.project_id=$1
                 AND c.owner_login=$2 AND r.status IN ('queued','running')",
            )
            .bind(project)
            .bind(&m.login)
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE runs r SET job_wake='skipped' FROM conversations c
               WHERE r.conversation_id=c.id AND c.project_id=$1 AND c.owner_login=$2 AND r.job_wake='pending'")
                .bind(project).bind(&m.login).execute(&mut *tx).await?;
            sqlx::query(
                "UPDATE background_jobs SET cancel_requested=true,argv=NULL,
                state=CASE WHEN state='queued' THEN 'cancelled' ELSE state END,
                finished_at=CASE WHEN state='queued' THEN now() END
                WHERE project_id=$1 AND owner_login=$2 AND state IN ('queued','running')",
            )
            .bind(project)
            .bind(&m.login)
            .execute(&mut *tx)
            .await?;
            "removed"
        }
        _ => return Err(bad("Role must be admin, user or remove.")),
    };
    tx.commit().await?;
    if m.role == "remove" {
        app.markdown.revoke(project, &m.login);
        withdraw_keys(&app, project, &m.login).await?;
    }
    app.access_changed();
    Ok(Json(json!({"ok":true,"status":status})))
}

/// A removed member's runs stop using their keys now, not when the run's
/// cancellation lands: the run tokens end, and so does research they started
/// from this project, or all of it once they are in no project. Their vault
/// entries stay sealed and unusable, like their chats and sign-ins, and
/// return with a new membership.
async fn withdraw_keys(app: &App, project: Uuid, login: &str) -> sqlx::Result<()> {
    let left: bool = sqlx::query_scalar("SELECT NOT EXISTS(SELECT FROM members WHERE login=$1)")
        .bind(login)
        .fetch_one(&app.db)
        .await?;
    crate::vault::proxy::withdraw(login, (!left).then_some(project));
    let research: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM research_runs WHERE login=$1 AND status IN ('queued','running')
           AND ($2 OR project_id=$3)",
    )
    .bind(login)
    .bind(left)
    .bind(project)
    .fetch_all(&app.db)
    .await?;
    for id in research {
        crate::research::stop(app, login, id).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Reply {
    action: String,
}

async fn respond(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(reply): Json<Reply>,
) -> Api {
    let join = match reply.action.as_str() {
        "join" => true,
        "decline" => false,
        _ => return Err(bad("Join or decline this invitation.")),
    };
    let mut tx = app.db.begin().await?;
    let project = sqlx::query_scalar::<_, Uuid>(
        "SELECT p.id FROM projects p JOIN project_invitations i ON i.project_id=p.id
         WHERE i.id=$1 AND i.login=$2 FOR UPDATE OF p",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    let role = sqlx::query_scalar::<_, String>(
        "DELETE FROM project_invitations WHERE id=$1 AND login=$2 RETURNING role",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| conflict("The invitation has changed. Check your invitations."))?;
    if join {
        sqlx::query("INSERT INTO members(project_id,login,role) VALUES ($1,$2,$3)")
            .bind(project)
            .bind(login)
            .bind(role)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    app.access_changed();
    Ok(Json(
        json!({"ok":true,"project_id":join.then_some(project)}),
    ))
}
