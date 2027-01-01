//! Detached check commands, several at once as the host has room, independent
//! of the agent turn. Every lookup is scoped to an accepted member and, for an agent,
//! its exact chat. A project admin has no extra access to another person's log.
mod agent;
mod news;
mod worker;
pub use agent::{Agent, Mailbox};
pub(crate) use news::{News, Of};
pub(crate) use worker::name as log_name;
pub(crate) use worker::{continue_chat, goes_on, going_round};
pub use worker::{expire, recover, worker};

use crate::{
    Api, App,
    api::{access, text},
    auth::{LocalConnection, Operator},
    bad,
    changes::What,
    conflict, denied, missing, runner,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path as FilePath;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{project}/jobs", get(list).post(start))
        .route("/api/jobs/{job}", get(read))
        .route("/api/jobs/{job}/kill", post(kill))
}

/// Jobs running or waiting on the whole server.
const ACTIVE: i64 = 50;

#[derive(Deserialize)]
struct Start {
    label: String,
    argv: Vec<String>,
    timeout: i32,
    request_key: Uuid,
}

impl Start {
    fn validate(&self) -> Api<()> {
        let label = text(&self.label, 120)?;
        if label.chars().any(char::is_control) || self.request_key.is_nil() {
            return Err(bad("Use a single-line job label and a unique request ID."));
        }
        if !(1..=86400).contains(&self.timeout) {
            return Err(bad("Timeout must be 1–86400 seconds."));
        }
        if self
            .argv
            .first()
            .is_none_or(|program| program.trim().is_empty())
            || self.argv.len() > 256
            || self.argv.iter().any(|arg| arg.contains('\0'))
            || self.argv.iter().map(String::len).sum::<usize>() > 32768
        {
            return Err(bad("Supply a command and at most 32 KiB of arguments."));
        }
        Ok(())
    }
}

struct Scope<'a> {
    app: &'a App,
    login: &'a str,
    conversation: Option<Uuid>,
}
impl<'a> Scope<'a> {
    fn user(app: &'a App, login: &'a str) -> Self {
        Self {
            app,
            login,
            conversation: None,
        }
    }

    async fn rows(&self, project: Option<Uuid>, job: Option<i64>, tail: bool) -> Api<Vec<Value>> {
        Ok(sqlx::query_scalar(include_str!("job_view.sql"))
            .bind(self.login)
            .bind(project)
            .bind(self.conversation)
            .bind(job)
            .bind(tail)
            .fetch_all(&self.app.db)
            .await?)
    }

    async fn get(&self, id: i64, tail: bool) -> Api<Value> {
        self.rows(None, Some(id), tail)
            .await?
            .pop()
            .ok_or_else(missing)
    }

    async fn cancel(&self, id: i64) -> Api<Value> {
        let stopped = sqlx::query_scalar::<_,i64>(
            "UPDATE background_jobs j SET cancel_requested=true,
             state=CASE WHEN state='queued' THEN 'cancelled' ELSE state END,
             finished_at=CASE WHEN state='queued' THEN now() END,argv=NULL
             WHERE j.owner_login=$1 AND j.id=$2 AND state IN ('queued','running')
             AND EXISTS (SELECT FROM members m WHERE m.login=j.owner_login AND m.project_id=j.project_id)
             AND ($3::uuid IS NULL OR EXISTS (SELECT FROM runs r WHERE r.id=j.source_run AND r.conversation_id=$3))
             RETURNING id")
            .bind(self.login).bind(id).bind(self.conversation)
            .fetch_optional(&self.app.db).await?;
        if stopped.is_some() {
            self.app.private_changed_in(
                self.login,
                self.conversation.map(What::of).unwrap_or_default(),
            );
        }
        self.get(id, false).await
    }

    async fn start(&self, project: Uuid, source: Option<Uuid>, req: Start) -> Api<Value> {
        req.validate()?;
        // Never accept a path over HTTP or from the harness. A CLI command
        // uses committed HEAD. An agent's job uses a snapshot of the checkout
        // it works in or, for an Ask, looks at.
        let cwd = sqlx::query_scalar::<_, String>(
            "SELECT CASE WHEN $3::uuid IS NULL OR r.worktree='' THEN p.path ELSE r.worktree END
             FROM projects p JOIN members m ON m.project_id=p.id
             LEFT JOIN conversations c ON c.project_id=p.id AND c.owner_login=m.login AND c.id=$4
             LEFT JOIN runs r ON r.conversation_id=c.id AND r.id=$3
             WHERE p.id=$1 AND m.login=$2 AND ($3 IS NULL OR
                (r.status='running' AND NOT r.cancel_requested))",
        )
        .bind(project)
        .bind(self.login)
        .bind(source)
        .bind(self.conversation)
        .fetch_one(&self.app.db)
        .await?;
        let tree = runner::job_tree(FilePath::new(&cwd), source.is_some())
            .await
            .map_err(|_| bad("Could not snapshot the job checkout."))?;

        let mut tx = self.app.db.begin().await?;
        // Serialize the short admission check only. Child processes never
        // hold DB connections or locks while running.
        sqlx::query("SELECT pg_advisory_xact_lock(1820103371)")
            .execute(&mut *tx)
            .await?;
        let existing = sqlx::query_scalar::<_,i64>("SELECT id FROM background_jobs
            WHERE project_id=$1 AND owner_login=$2 AND request_key=$3 AND source_run IS NOT DISTINCT FROM $4")
            .bind(project).bind(self.login).bind(req.request_key).bind(source)
            .fetch_optional(&mut *tx).await?;
        if let Some(id) = existing {
            tx.commit().await?;
            return self.get(id, false).await;
        }
        if sqlx::query_scalar::<_, bool>(
            "SELECT count(*)>=$1 FROM background_jobs WHERE state IN ('queued','running')",
        )
        .bind(ACTIVE)
        .fetch_one(&mut *tx)
        .await?
        {
            return Err(conflict(
                "50 jobs are already running or waiting. Wait for one to finish.",
            ));
        }
        if let Some(parent) = source {
            sqlx::query(
                "UPDATE runs SET job_wake=CASE WHEN job_follow_up THEN 'pending' ELSE 'off' END
                WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
            )
            .bind(parent)
            .fetch_one(&mut *tx)
            .await?;
        }
        let id = sqlx::query_scalar::<_,i64>(
            "INSERT INTO background_jobs(project_id,owner_login,source_run,request_key,label,tree,timeout_seconds,argv)
            SELECT $1,$2,$3,$4,$5,$6,$7,$8 FROM members WHERE project_id=$1 AND login=$2 RETURNING id")
            .bind(project).bind(self.login).bind(source).bind(req.request_key)
            .bind(req.label.trim()).bind(tree).bind(req.timeout).bind(&req.argv)
            .fetch_one(&mut *tx).await?;
        tx.commit().await?;
        self.app
            .private_changed_in(self.login, What::work(project, source));
        self.get(id, false).await
    }
}

async fn start(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Path(project): Path<Uuid>,
    Json(req): Json<Start>,
) -> Api {
    if !local {
        return Err(denied());
    }
    Ok(Json(
        Scope::user(&app, &login).start(project, None, req).await?,
    ))
}
async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
) -> Api {
    access(&app, project, &login, false).await?;
    let jobs = Scope::user(&app, &login)
        .rows(Some(project), None, false)
        .await?;
    Ok(Json(json!({"jobs":jobs})))
}
async fn read(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<i64>,
) -> Api {
    Ok(Json(Scope::user(&app, &login).get(id, true).await?))
}
async fn kill(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<i64>,
) -> Api {
    Ok(Json(Scope::user(&app, &login).cancel(id).await?))
}
