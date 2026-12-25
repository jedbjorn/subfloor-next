//! Project opt-in and private, on-demand snapshots of an approved Git handoff.
pub(crate) mod acceptance;
pub(crate) mod bot_pr;
pub(crate) mod boundary;
pub(crate) mod broker;
mod checks;
mod compare;
mod credential;
pub(crate) mod dependabot;
pub(crate) mod draft;
pub(crate) mod found;
mod maintenance;
pub(crate) mod merge;
mod open;
pub(crate) mod overview;
pub(crate) mod pulls;
mod push;
pub(crate) mod sync;
pub(crate) mod watch;
pub(crate) use maintenance::{Boundary, bot_ready, observe};

use crate::{
    Api, App,
    auth::{LOCAL, LocalConnection, Operator},
    bad, conflict, denied, missing,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use broker::Repository;
use checks::Key;
use compare::{Pin, Snapshot};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use std::time::{Duration, SystemTime};
use tokio::{sync::Semaphore, time::timeout};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/github", get(project).post(configure))
        .route(
            "/api/projects/{id}/github/words",
            get(boundary::words::show).post(boundary::words::save),
        )
        .route("/api/runs/{id}/github", get(show).post(check))
        .route(
            "/api/runs/{id}/github/open",
            get(open::show).post(open::open),
        )
        .route("/api/runs/{id}/github/allow", post(boundary::allow))
        .route("/api/runs/{id}/github/repair", post(boundary::repair))
        .route("/api/runs/{id}/github/set-aside", post(boundary::set_aside))
        .route(
            "/api/runs/{id}/github/watch",
            get(watch::show).post(watch::check),
        )
        .route("/api/projects/{id}/pull-requests", get(watch::project))
        .route("/api/pull-requests", get(pulls::list))
        .route(
            "/api/projects/{id}/pull-requests/{number}/merge",
            post(merge::grant),
        )
        .route(
            "/api/projects/{id}/pull-requests/{number}/merge/revoke",
            post(merge::revoke),
        )
        .route("/api/projects/{id}/merge-command", post(merge::command))
        .route(
            "/api/projects/{id}/merge-settings",
            get(merge::settings).post(merge::configure),
        )
        .route(
            "/api/runs/{id}/merges",
            get(merge::sprint_show).post(merge::sprint_set),
        )
}

#[derive(sqlx::FromRow, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    revision: i64,
    repository: String,
    ci: String,
    #[sqlx(json)]
    required: Vec<Key>,
    #[serde(default)]
    can_edit: bool,
    #[serde(default)]
    can_bind: bool,
}

impl Settings {
    fn validate(&self) -> Api<()> {
        if !self.repository.is_empty() && !broker::valid_repository(&self.repository) {
            return Err(bad("Enter a GitHub owner and repository as owner/repo."));
        }
        let keys = &self.required;
        if !matches!(self.ci.as_str(), "off" | "advisory" | "required")
            || (self.repository.is_empty() && self.ci != "off")
            || (self.ci == "required") == keys.is_empty()
            || keys.len() > 16
            || keys
                .iter()
                .enumerate()
                .any(|(i, k)| !k.valid() || keys[..i].contains(k))
        {
            return Err(bad(
                "Choose Off, Advisory or Required. Only Required takes a list of 1–16 distinct checks with an issuer ID and a name up to 160 bytes.",
            ));
        }
        Ok(())
    }
}

async fn settings(db: &mut PgConnection, id: Uuid, login: &str, local: bool) -> Api<Settings> {
    Ok(sqlx::query_as(
        "SELECT coalesce(g.revision,0) AS revision, coalesce(g.repository,'') AS repository,
                coalesce(g.ci,'off') AS ci, coalesce(g.required,'[]') AS required,
                m.role='admin' AS can_edit, m.role='admin' AND $3 AS can_bind
         FROM members m LEFT JOIN github_projects g ON g.project_id=m.project_id
         WHERE m.project_id=$1 AND m.login=$2",
    )
    .bind(id)
    .bind(login)
    .bind(local && login == LOCAL)
    .fetch_one(db)
    .await?)
}

async fn project(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Path(id): Path<Uuid>,
) -> Api {
    let mut db = app.db.acquire().await?;
    Ok(Json(json!(settings(&mut db, id, &login, local).await?)))
}

async fn configure(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Path(id): Path<Uuid>,
    Json(input): Json<Settings>,
) -> Api {
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "SELECT 1 FROM projects p JOIN members m ON m.project_id=p.id
        WHERE p.id=$1 AND m.login=$2 FOR UPDATE OF p, m",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    let old = settings(&mut tx, id, &login, local).await?;
    let rebind = input.repository != old.repository;
    if !old.can_edit || (rebind && !old.can_bind) {
        return Err(denied());
    }
    if old.revision != input.revision {
        return Err(conflict("GitHub settings changed. Reload before saving."));
    }
    input.validate()?;
    if rebind {
        sqlx::query("DELETE FROM github_receipts WHERE project_id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query(
        "INSERT INTO github_projects(project_id,revision,repository,ci,required)
         VALUES ($1,1,$2,$3,$4) ON CONFLICT(project_id) DO UPDATE SET
         revision=github_projects.revision+1, repository=$2, ci=$3, required=$4,
         found=github_projects.found AND github_projects.repository=$2,
         private_at=CASE WHEN github_projects.repository=$2 THEN github_projects.private_at END,
         private=CASE WHEN github_projects.repository=$2 THEN github_projects.private END",
    )
    .bind(id)
    .bind(input.repository)
    .bind(input.ci)
    .bind(json!(input.required))
    .execute(&mut *tx)
    .await?;
    let saved = settings(&mut tx, id, &login, local).await?;
    tx.commit().await?;
    // A changed connection lets parked pull requests be read again.
    watch::wake();
    // Without one, finished work that waited for its merge concludes.
    crate::conductor::parallel::wake();
    app.changed();
    Ok(Json(json!(saved)))
}

#[derive(Serialize)]
struct Review {
    #[serde(skip)]
    project: Uuid,
    #[serde(skip)]
    fingerprint: Vec<u8>,
    #[serde(skip)]
    source: Option<sqlx::types::Json<bot_pr::Source>>,
    #[serde(skip)]
    path: String,
    base: String,
    tree: String,
    settings: Settings,
    receipt: Option<Value>,
    previous: Option<Value>,
}

fn invalidate(receipt: &mut Value) {
    receipt["ready"] = json!(false);
    receipt["stale"] = json!(true);
}

// Read the approval, membership, binding and current receipt under one lock.
// Locking the run also covers concurrent attempts to save its first receipt.
async fn review(db: &mut PgConnection, run: Uuid, login: &str, local: bool) -> Api<Review> {
    let (project, fingerprint, base, tree, source, path) = sqlx::query_as(
        "SELECT p.id,r.review_fingerprint,r.delivery#>>'{rounds,-1,base}',r.delivery#>>'{rounds,-1,tree}',
            r.delivery->'bot_pr',p.path
         FROM runs r JOIN conversations c ON r.conversation_id=c.id
         JOIN projects p ON p.id=c.project_id
         JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND git_handoff(r,p.id,true)
         FOR SHARE OF p,m,c FOR UPDATE OF r",
    ).bind(run).bind(login).fetch_one(&mut *db).await?;
    let settings = settings(db, project, login, local).await?;
    let mut result = Review {
        project,
        fingerprint,
        source,
        path,
        base,
        tree,
        settings,
        receipt: None,
        previous: None,
    };
    if let Some((revision, mut receipt, previous, stale)) =
        sqlx::query_as::<_, (i64, Value, Option<Value>, bool)>(
            "SELECT h.revision,h.receipt,h.previous,coalesce(
                pr.bot_pr @> '{\"local\":false,\"receipt\":{\"stale\":true}}', false)
         FROM github_receipts h LEFT JOIN maintenance_pr_reviews pr ON pr.run_id=h.run_id
         WHERE h.run_id=$1 AND h.project_id=$2 AND h.login=$3 AND h.fingerprint=$4",
        )
        .bind(run)
        .bind(project)
        .bind(login)
        .bind(&result.fingerprint)
        .fetch_optional(db)
        .await?
    {
        if stale || revision != result.settings.revision {
            invalidate(&mut receipt);
        }
        result.receipt = Some(receipt);
        result.previous = previous;
    }
    Ok(result)
}

async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Path(run): Path<Uuid>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let data = review(&mut tx, run, &login, local).await?;
    tx.commit().await?;
    Ok(Json(json!(data)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    revision: i64,
    number: i32,
    expected: Option<Uuid>,
}

impl Review {
    fn expect(&self, revision: i64, expected: Option<Uuid>) -> Api<()> {
        let saved = self.receipt.as_ref().map(|r| &r["id"]);
        if revision != self.settings.revision || saved != expected.map(|id| json!(id)).as_ref() {
            return Err(conflict(
                "The pull request or settings changed. Reload and check again.",
            ));
        }
        Ok(())
    }

    async fn save(
        &mut self,
        db: &mut PgConnection,
        run: Uuid,
        login: &str,
        receipt: Value,
    ) -> sqlx::Result<()> {
        if let Some(mut old) = self.receipt.take()
            && old["number"] != receipt["number"]
        {
            invalidate(&mut old);
            self.previous = Some(old);
        }
        sqlx::query(
            "INSERT INTO github_receipts(run_id,project_id,login,fingerprint,revision,receipt,previous)
             VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT(run_id) DO UPDATE SET
             project_id=$2,login=$3,fingerprint=$4,revision=$5,receipt=$6,previous=$7",
        )
        .bind(run).bind(self.project).bind(login).bind(&self.fingerprint).bind(self.settings.revision)
        .bind(&receipt).bind(&self.previous).execute(db).await?;
        self.receipt = Some(receipt);
        Ok(())
    }

    fn exact(&self) -> Option<&bot_pr::Source> {
        self.source.as_deref().filter(|s| s.tree == self.tree)
    }

    async fn lookup(&self, db: &PgPool, number: i32) -> Snapshot {
        let repo = Repository {
            db,
            project: self.project,
            revision: self.settings.revision,
            name: &self.settings.repository,
        };
        lookup(
            &repo,
            number,
            &self.base,
            &self.tree,
            &self.settings,
            self.exact().map(|source| Pin {
                source,
                updated: None,
            }),
        )
        .await
    }
}

async fn lookup(
    repo: &Repository<'_>,
    number: i32,
    base: &str,
    tree: &str,
    settings: &Settings,
    pin: Option<Pin<'_>>,
) -> Snapshot {
    static READS: Semaphore = Semaphore::const_new(2);
    let ci = settings.ci != "off";
    let request = async {
        let _slot = READS.try_acquire()?;
        compare::compare(repo, number, base, tree, ci, &settings.required, pin).await
    };
    timeout(Duration::from_secs(25), request)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_else(|| Snapshot::empty("unavailable", ci))
}

fn receipt(snapshot: Snapshot, number: i32, id: Uuid) -> Value {
    let mut data = json!(snapshot);
    data["id"] = json!(id);
    data["number"] = json!(number);
    data["checked_ms"] = json!(
        SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_millis()
    );
    data["stale"] = json!(false);
    data
}

async fn check(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
    Path(run): Path<Uuid>,
    Json(input): Json<Request>,
) -> Api {
    let mut access = app.permissions.subscribe();
    let mut tx = app.db.begin().await?;
    let mut start = review(&mut tx, run, &login, local).await?;
    start.expect(input.revision, input.expected)?;
    if input.number < 1 || start.settings.repository.is_empty() {
        return Err(bad(
            "Connect a GitHub repository and enter a positive PR number.",
        ));
    }
    if let Some(source) = start.source.as_deref() {
        source.allow(input.number, &start.tree)?;
    }
    let id = Uuid::new_v4();
    let ci = start.settings.ci != "off";
    // Persist the attempt first. A disconnect or server crash cannot leave
    // the old success current. Never hold a transaction during CLI work.
    start
        .save(
            &mut tx,
            run,
            &login,
            receipt(Snapshot::empty("unconfirmed", ci), input.number, id),
        )
        .await?;
    tx.commit().await?;
    app.private_changed(&login);
    let mut result = tokio::select! {
        _ = access.changed() => return Err(missing()),
        outcome = start.lookup(&app.db, input.number) => receipt(outcome, input.number, id),
    };
    let mut tx = app.db.begin().await?;
    let mut finish = review(&mut tx, run, &login, local).await?;
    finish.expect(input.revision, Some(id))?;
    if access.has_changed().unwrap_or(true) || finish.fingerprint != start.fingerprint {
        return Err(missing());
    }
    if finish.exact().is_some()
        && !crate::runner::acceptance::still_head(&finish.path, &finish.base).await
    {
        invalidate(&mut result);
    }
    finish.save(&mut tx, run, &login, result).await?;
    if finish.exact().is_some() {
        finish = review(&mut tx, run, &login, local).await?;
    }
    tx.commit().await?;
    app.private_changed(&login);
    Ok(Json(json!(finish)))
}
