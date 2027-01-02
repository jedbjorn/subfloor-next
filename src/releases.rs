//! Releases: a project's own files, published on GitHub. An agent starts one
//! and follows it; the server builds it from one recorded commit with the
//! project's own steps, checks, has REV use it, signs, publishes and compares. The agent
//! never sees the signing key or a GitHub sign-in. A release is never a
//! server deploy: where publishing deploys, a person publishes.
mod cards;
mod cleanup;
pub(crate) mod drive;
mod github;
mod log;
mod news;
mod plan;
pub(crate) mod results;
pub(crate) mod scan;
mod worker;
pub(crate) use news::{news, waits, wake};
#[cfg(test)]
pub(crate) use worker::test_recovery;
pub use worker::{expire, recover, worker};

use crate::{
    Api, App,
    api::access,
    auth::{LOCAL, Operator},
    bad,
    changes::{About, What},
    conflict, denied,
    github::{
        boundary::{self, Checker, Finding},
        broker::{Repository, valid_tag},
    },
    missing, vault,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{project}/releases", get(list).post(settings))
        .route("/api/releases/{release}", get(read))
        .route("/api/releases/{release}/log", get(read_log))
        .route("/api/releases/{release}/stop", post(stop))
        .route("/api/releases/{release}/continue", post(go_on))
        .route("/api/releases/{release}/publish", post(publish))
        .route("/api/releases/{release}/allow", post(allow))
}

/// Publishing `v` is a person's step: it deploys to a server, or whoever
/// started it is no admin of the project. Where merging deploys, a release
/// counts as doing so too until someone says it does not.
const WAITS: &str = "v.deploys OR (SELECT coalesce(p.release_deploys,p.merge_deploys,false) FROM projects p
        WHERE p.id=v.project_id)
    OR NOT EXISTS(SELECT FROM members a WHERE a.project_id=v.project_id AND a.login=v.login AND a.role='admin')";

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    login: String,
    version: String,
    tag: Option<String>,
    commit_id: Option<String>,
    prerelease: bool,
    status: String,
    step: String,
    detail: Option<String>,
    problem: Option<String>,
    findings: Option<sqlx::types::Json<Vec<Finding>>>,
    url: Option<String>,
    #[sqlx(json)]
    files: Value,
    after_sprint: bool,
    deploys: bool,
    admin: bool,
    cancel_requested: bool,
    test_interrupted: bool,
    /// Its live drive found something to fix: only another commit helps.
    sent_back: bool,
    /// GitHub was away: the step goes again by itself.
    retrying: bool,
    at: i64,
}

impl Row {
    /// Where it stands, in one line. People and agents read the same.
    fn line(&self) -> String {
        let with = |what: &str| match &self.detail {
            Some(detail) => format!("{what} · {detail}"),
            None => what.into(),
        };
        if self.cancel_requested && matches!(self.status.as_str(), "waiting" | "running" | "held") {
            return "Stopping".into();
        }
        match (self.status.as_str(), self.step.as_str()) {
            ("waiting", _) if self.detail.as_deref() == Some(crate::vault::WAITS) => {
                crate::vault::WAITS.into()
            }
            ("waiting", _) if self.retrying => "Waiting for GitHub".into(),
            ("waiting", "check") if self.after_sprint => "Waiting for the merge".into(),
            ("waiting", _) => "Waiting for room on the server".into(),
            ("running", "check") => "Checking the commit".into(),
            ("running", "build") => with("Building"),
            ("running", "files") => "Looking for secrets".into(),
            ("running", "test") => with("Testing"),
            ("running", "drive") => with("Live drive"),
            ("running", "sign") => "Signing".into(),
            ("running", "upload") => with("Uploading"),
            ("running", "publish") => "Publishing".into(),
            ("running", _) => with("Comparing the downloads"),
            ("held", "drive") => {
                "The live drive gave no clear answer. A project admin can publish it or stop it."
                    .into()
            }
            ("held", _) if self.deploys => {
                "Ready. Publishing deploys to a server, so a project admin does it.".into()
            }
            ("held", _) => "Ready. A project admin publishes it.".into(),
            ("published", _) => "Published".into(),
            ("cancelled", _) => "Stopped".into(),
            _ => self
                .problem
                .clone()
                .unwrap_or_else(|| "It did not finish.".into()),
        }
    }

    fn may(&self, login: &str) -> bool {
        self.admin || self.login == login
    }

    fn view(&self, login: &str) -> Value {
        let own = self.may(login);
        let public = self.step == "compare" || self.step == "done";
        let findings: Vec<Value> = self
            .findings
            .iter()
            .flat_map(|f| f.0.iter())
            .map(|f| {
                json!({"place": f.place, "line": f.line, "kind": f.kind, "stand_in": f.stand_in,
                    "name": f.name.as_ref().filter(|_| f.holder.as_deref().unwrap_or(LOCAL) == login),
                    "key": boundary::key(f)})
            })
            .collect();
        let failed = self.status == "failed" && !self.cancel_requested;
        let open = matches!(self.status.as_str(), "waiting" | "running" | "held");
        json!({
            "id": self.id, "version": self.version, "tag": self.tag,
            "commit": self.commit_id.as_deref().map(|c| &c[..12]), "prerelease": self.prerelease,
            "status": self.status, "step": self.step, "line": self.line(), "findings": findings,
            "url": self.url, "files": self.files, "by": self.login, "at": self.at,
            "can": {
                "stop": own && !self.cancel_requested && open && !public
                    && !(self.status == "running" && self.step == "publish"),
                "continue": own && failed && !self.test_interrupted && !self.sent_back && findings.is_empty(),
                "clean_up": own && failed && !public,
                "publish": self.admin && self.status == "held" && !self.cancel_requested,
                "allow": self.admin && failed && findings.iter().any(|f| !f["key"].is_null()),
            },
        })
    }
}

const ROW: &str = "SELECT v.id,v.login,v.version,v.tag,v.commit_id,v.prerelease,v.status,v.step,
        CASE WHEN box_wait.id IS NOT NULL THEN concat_ws(' · ',
            CASE WHEN v.step='test' THEN v.detail ELSE 'REV is waiting for a test box' END,
            box_wait.problem) ELSE v.detail END AS detail,v.problem,
        v.findings,v.url,coalesce(v.files,'[]') AS files,v.after_sprint IS NOT NULL AS after_sprint,
        v.deploys OR (SELECT coalesce(p.release_deploys,p.merge_deploys,false) FROM projects p WHERE p.id=v.project_id) AS deploys,
        m.role='admin' AS admin,v.cancel_requested,v.retry_at IS NOT NULL AS retrying,run_ms(coalesce(v.finished_at,v.created_at)) AS at,
        v.step='test' AND EXISTS(SELECT FROM box_release_actions a WHERE a.release_id=v.id AND a.action='test'
            AND (a.test_batch=v.test_batch OR a.test_batch IS NULL)
            AND a.state IN ('started','timed_out','uncertain')) AS test_interrupted,
        coalesce(v.drive->>'answer'='fixes',false) AS sent_back
    FROM releases v JOIN members m ON m.project_id=v.project_id AND m.login=$1
    LEFT JOIN LATERAL (
        SELECT q.id,q.problem FROM box_queue q
        WHERE q.finished_at IS NULL AND q.status IN ('waiting','blocked','preparing')
            AND v.status='running' AND v.step IN ('test','drive')
            AND (q.release_id=v.id OR q.run_id IN (SELECT id FROM runs
                WHERE v.step='drive' AND live_drive=v.test_batch AND status='running'))
        ORDER BY q.created_at DESC LIMIT 1
    ) box_wait ON true";

/// The project's latest releases, newest first.
async fn rows(app: &App, project: Uuid, login: &str, limit: i64) -> sqlx::Result<Vec<Row>> {
    sqlx::query_as(&format!(
        "{ROW} WHERE v.project_id=$2 ORDER BY v.created_at DESC,v.id LIMIT $3"
    ))
    .bind(login)
    .bind(project)
    .bind(limit)
    .fetch_all(&app.db)
    .await
}

async fn one(app: &App, id: Uuid, login: &str) -> Api<Row> {
    sqlx::query_as(&format!("{ROW} WHERE v.id=$2"))
        .bind(login)
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or_else(missing)
}

/// The release a person should know about: one under way, or a last one that
/// did not finish.
pub(crate) async fn current(app: &App, project: Uuid, login: &str) -> sqlx::Result<Option<Value>> {
    let last = rows(app, project, login, 1).await?;
    Ok(last
        .first()
        .filter(|r| !matches!(r.status.as_str(), "published" | "cancelled"))
        .map(|r| r.view(login)))
}

pub(crate) async fn waiting_on(db: &sqlx::PgPool, login: &str) -> sqlx::Result<Vec<Value>> {
    let rows = sqlx::query_as::<_, Row>(&format!(
        "{ROW} WHERE (v.login=$1 OR m.role='admin') AND NOT v.cancel_requested
           AND ((v.status='running' AND ((v.step='test' AND v.detail LIKE 'Waiting for%test box%')
                                      OR (v.step='drive' AND box_wait.id IS NOT NULL)))
                OR (v.status='waiting' AND v.step='check' AND v.after_sprint IS NOT NULL)
                OR (v.status='failed' AND v.finished_at>now()-interval '24 hours'
                    AND v.step IN ('check','test') AND v.findings IS NULL))
         ORDER BY v.created_at DESC LIMIT 100",
    ))
    .bind(login)
    .fetch_all(db)
    .await?;
    Ok(rows.iter().map(|row| row.view(login)).collect())
}

/// The end of a release's log, without the vault's values.
fn log(app: &App, id: Uuid) -> String {
    log::read(&worker::folder(app, id).join("log"), None)
        .ok()
        .and_then(|(_, tail)| tail)
        .unwrap_or_default()
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Part {
    #[default]
    All,
    List,
    Settings,
}

#[derive(Default, Deserialize)]
struct ReleaseView {
    #[serde(default)]
    part: Part,
}

async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Query(view): Query<ReleaseView>,
) -> Api {
    access(&app, project, &login, false).await?;
    let (deploys, admin, path, github) = sqlx::query_as::<_, (Option<bool>, bool, String, bool)>(
        "SELECT coalesce(p.release_deploys,p.merge_deploys),m.role='admin',p.path,
            EXISTS(SELECT FROM github_projects g WHERE g.project_id=p.id AND g.repository<>'')
         FROM projects p JOIN members m ON m.project_id=p.id WHERE p.id=$1 AND m.login=$2",
    )
    .bind(project)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    let mut result = json!({"github": github, "can_edit": admin});
    if !matches!(view.part, Part::Settings) {
        result["releases"] = json!(
            rows(&app, project, &login, 20)
                .await?
                .iter()
                .map(|r| r.view(&login))
                .collect::<Vec<_>>()
        );
        result["audits"] = crate::audit::beside(&app, project, &login).await?;
    }
    if matches!(view.part, Part::List) {
        return Ok(Json(result));
    }
    // As the default branch has it, as last read from GitHub, or else the
    // checkout. A release reads it from its own commit.
    let branch: Option<String> = sqlx::query_scalar(
        "SELECT branch FROM releases WHERE project_id=$1 AND branch IS NOT NULL
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(project)
    .fetch_optional(&app.db)
    .await?;
    let base = branch.map(|b| crate::runner::follow::base_ref(&b));
    let mut text = None;
    for from in base.iter().map(String::as_str).chain(["HEAD"]) {
        let read = crate::runner::release::read(std::path::Path::new(&path), from, plan::FILE);
        text = read.await.ok().flatten();
        if text.is_some() {
            break;
        }
    }
    let steps = match text.map(|t| plan::Plan::read(&t)) {
        Some(Ok(plan)) => json!({"plan": plan}),
        Some(Err(problem)) => json!({"problem": problem}),
        None => Value::Null,
    };
    let key = match vault::get() {
        Some(vault) => vault.signing_public(project).await?,
        None => None,
    };
    result["file"] = json!(plan::FILE);
    result["steps"] = steps;
    result["deploys"] = json!(deploys == Some(true));
    result["key"] = json!(key.map(|k| json!({"line": k.line(), "fingerprint": k.fingerprint()})));
    Ok(Json(result))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    deploys: bool,
}

async fn settings(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Query(view): Query<ReleaseView>,
    Json(input): Json<Settings>,
) -> Api {
    access(&app, project, &login, true).await?;
    sqlx::query("UPDATE projects SET release_deploys=$2 WHERE id=$1")
        .bind(project)
        .bind(input.deploys)
        .execute(&app.db)
        .await?;
    app.changed_in(What::project(project).on(About::Releases));
    list(
        State(app),
        Extension(Operator(login)),
        Path(project),
        Query(view),
    )
    .await
}

async fn read(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let row = one(&app, id, &login).await?;
    let mut view = row.view(&login);
    view["log"] = json!(log(&app, id));
    Ok(Json(view))
}

#[derive(Deserialize)]
struct LogView {
    tag: Option<String>,
    status: Option<String>,
}

async fn read_log(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Query(view): Query<LogView>,
) -> Api {
    let status: String = sqlx::query_scalar(
        "SELECT v.status FROM releases v JOIN members m ON m.project_id=v.project_id
         WHERE v.id=$1 AND m.login=$2",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(missing)?;
    let path = worker::folder(&app, id).join("log");
    let previous = view
        .tag
        .as_deref()
        .filter(|_| view.status.as_ref() == Some(&status));
    let (tag, tail) = log::read(&path, previous).map_err(|e| {
        eprintln!("Could not read a release's log: {e}");
        crate::bad("Could not read this log.")
    })?;
    let mut result = json!({"status": status, "tag": tag});
    if let Some(tail) = tail {
        result["log"] = json!(tail);
    }
    Ok(Json(result))
}

async fn stop(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let row = one(&app, id, &login).await?;
    Ok(Json(halt(&app, &row, &login).await?))
}

/// Stop it and take back what it left on GitHub.
async fn halt(app: &App, row: &Row, login: &str) -> Api<Value> {
    if !row.may(login) {
        return Err(denied());
    }
    let marked = sqlx::query(
        "UPDATE releases SET cancel_requested=true,retry_at=NULL,tries=0 WHERE id=$1 AND status IN ('waiting','running','held','failed')
         AND step NOT IN ('compare','done') AND NOT (status='running' AND step='publish')",
    )
    .bind(row.id)
    .execute(&app.db)
    .await?;
    if marked.rows_affected() == 0 {
        return Err(conflict(
            "Too late to stop this release: it is public or over.",
        ));
    }
    app.changed_in(What::about(About::Releases));
    worker::poke();
    Ok(one(app, row.id, login).await?.view(login))
}

async fn go_on(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let row = one(&app, id, &login).await?;
    Ok(Json(again(&app, &row, &login).await?))
}

/// Go on where a failed release stopped.
async fn again(app: &App, row: &Row, login: &str) -> Api<Value> {
    if !row.may(login) {
        return Err(denied());
    }
    if row.test_interrupted {
        return Err(conflict(
            "A test may still have effects. Check what ran before starting a new release.",
        ));
    }
    if row.sent_back {
        return Err(conflict(
            "The live drive found something to fix. Merge the fixes, then start this version again.",
        ));
    }
    let going = sqlx::query(
        "UPDATE releases v SET status='waiting',problem=NULL,findings=NULL,finished_at=NULL,crashes=0,started_at=now()
         WHERE id=$1 AND status='failed' AND NOT cancel_requested AND NOT EXISTS(SELECT FROM releases o
            WHERE o.project_id=v.project_id AND o.id<>v.id AND o.status IN ('waiting','running','held'))",
    )
    .bind(row.id)
    .execute(&app.db)
    .await?;
    if going.rows_affected() == 0 {
        return Err(conflict(
            "This release can't go on now: it did not fail, or another one is under way.",
        ));
    }
    app.changed_in(What::about(About::Releases));
    worker::poke();
    Ok(one(app, row.id, login).await?.view(login))
}

#[cfg(test)]
pub(crate) async fn assert_interrupted(app: &App, release: Uuid) {
    let row = one(app, release, LOCAL).await.unwrap();
    assert_eq!(row.view(LOCAL)["can"]["continue"], false);
    assert!(again(app, &row, LOCAL).await.is_err());
}

async fn publish(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let row = one(&app, id, &login).await?;
    if !row.admin {
        return Err(conflict("Ask a project admin to publish this release."));
    }
    let going = sqlx::query(
        "UPDATE releases SET status='waiting',approved_by=$2 WHERE id=$1 AND status='held' AND NOT cancel_requested",
    )
    .bind(id)
    .bind(&login)
    .execute(&app.db)
    .await?;
    if going.rows_affected() == 0 {
        return Err(conflict("This release does not wait any more."));
    }
    app.changed_in(What::about(About::Releases));
    worker::poke();
    Ok(Json(one(&app, id, &login).await?.view(&login)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Allow {
    key: String,
}

/// Send one found value as it is, now and later. With the last one the
/// release goes on.
async fn allow(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(choice): Json<Allow>,
) -> Api {
    let row = one(&app, id, &login).await?;
    if !row.admin {
        return Err(conflict("Ask a project admin to allow this."));
    }
    let findings = row
        .findings
        .as_ref()
        .map(|f| f.0.clone())
        .unwrap_or_default();
    let chosen = findings
        .iter()
        .find(|f| boundary::key(f) == Some(choice.key.as_str()));
    let Some((digest, kind)) = chosen.and_then(|f| Some((f.digest.clone()?, f.kind.clone()?)))
    else {
        return Err(missing());
    };
    let repository = sqlx::query_scalar::<_, String>("SELECT repository FROM releases WHERE id=$1")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    boundary::remember(&app.db, &repository, &digest, &kind, &login).await?;
    let left: Vec<_> = findings
        .into_iter()
        .filter(|f| f.digest.as_ref() != Some(&digest))
        .collect();
    if left.is_empty() {
        return Ok(Json(again(&app, &row, &login).await?));
    }
    sqlx::query("UPDATE releases SET findings=$2,problem=$3 WHERE id=$1 AND status='failed'")
        .bind(id)
        .bind(sqlx::types::Json(&left))
        .bind(boundary::refused(&left))
        .execute(&app.db)
        .await?;
    app.changed_in(What::about(About::Releases));
    Ok(Json(one(&app, id, &login).await?.view(&login)))
}

// ---------- The agent's `sc release` requests ----------

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
pub enum Request {
    #[serde(rename = "release_start")]
    Start(Start),
    #[serde(rename = "release_list")]
    List,
    #[serde(rename = "release_status")]
    Status { version: Option<String> },
    #[serde(rename = "release_log")]
    Log { version: Option<String> },
    #[serde(rename = "release_continue")]
    Continue { version: Option<String> },
    #[serde(rename = "release_stop")]
    Stop { version: Option<String> },
}

#[derive(Deserialize)]
pub struct Start {
    version: String,
    notes: String,
    #[serde(default)]
    commit: Option<String>,
    #[serde(default)]
    after_merge: bool,
    #[serde(default)]
    deploys: bool,
    #[serde(default)]
    prerelease: Option<bool>,
    #[serde(default)]
    all_tests: bool,
}

/// The run behind the request. Resolved by the host, never sent by the agent.
pub struct Caller {
    pub app: App,
    pub run: Uuid,
    pub conversation: Uuid,
    pub project: Uuid,
    pub login: String,
}

impl Caller {
    pub async fn handle(&self, request: Request) -> Api<Value> {
        let role = sqlx::query_scalar::<_, String>(
            "SELECT CASE WHEN r.live_drive IS NULL THEN c.role ELSE 'REV' END FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             WHERE r.id=$1 AND c.id=$2 AND c.project_id=$3 AND c.owner_login=$4
                AND r.status='running' AND NOT r.cancel_requested",
        )
        .bind(self.run)
        .bind(self.conversation)
        .bind(self.project)
        .bind(&self.login)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(denied)?;
        let changes = !matches!(
            request,
            Request::List | Request::Status { .. } | Request::Log { .. }
        );
        if changes && role == "REV" {
            return Err(conflict(
                "REV does not release. Say in your answer that it is ready; DEV or PLN starts it.",
            ));
        }
        match request {
            Request::List => {
                let rows = rows(&self.app, self.project, &self.login, 20).await?;
                Ok(
                    json!({"releases": rows.iter().map(|r| r.view(&self.login)).collect::<Vec<_>>()}),
                )
            }
            Request::Start(start) => self.start(start).await,
            Request::Status { version } => {
                let row = self.find(version).await?;
                news::read(&self.app.db, row.id, self.conversation).await?;
                Ok(row.view(&self.login))
            }
            Request::Log { version } => {
                let row = self.find(version).await?;
                let mut view = row.view(&self.login);
                view["log"] = json!(log(&self.app, row.id));
                Ok(view)
            }
            Request::Continue { version } => {
                let row = self.find(version).await?;
                again(&self.app, &row, &self.login).await
            }
            Request::Stop { version } => {
                let row = self.find(version).await?;
                halt(&self.app, &row, &self.login).await
            }
        }
    }

    /// The latest release, or the latest try at one version.
    async fn find(&self, version: Option<String>) -> Api<Row> {
        let version = version.map(|v| v.trim().trim_start_matches('v').to_owned());
        sqlx::query_as(&format!(
            "{ROW} WHERE v.project_id=$2 AND ($3::text IS NULL OR v.version=$3)
             ORDER BY v.created_at DESC,v.id LIMIT 1"
        ))
        .bind(&self.login)
        .bind(self.project)
        .bind(version)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| conflict("This project has no such release."))
    }

    async fn start(&self, start: Start) -> Api<Value> {
        let version = start.version.trim().trim_start_matches('v').to_owned();
        if !version.starts_with(|c: char| c.is_ascii_digit())
            || version.len() > 64
            || !valid_tag(&version)
        {
            return Err(bad(
                "Give the version as numbers, such as 1.4.0 or 1.4.0-beta.2.",
            ));
        }
        let given = start.notes.trim();
        let notes = crate::attribution::clean(given);
        let mut changed = Vec::new();
        if notes.trim() != given {
            changed.push("attribution lines are taken out");
        }
        let notes = notes.trim();
        if notes.is_empty() || notes.len() > 100_000 {
            return Err(bad(
                "Write release notes: what changed for the people who use it.",
            ));
        }
        if start.after_merge && start.commit.is_some() {
            return Err(bad("Use --after-merge or --commit, not both."));
        }
        let commit = start.commit.as_deref().map(str::trim);
        if commit.is_some_and(|c| {
            !(7..=64).contains(&c.len()) || !c.bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            return Err(bad("Give the commit as its ID."));
        }
        let (repository, revision) = sqlx::query_as::<_, (String, i64)>(
            "SELECT repository,revision FROM github_projects WHERE project_id=$1 AND repository<>''",
        )
        .bind(self.project)
        .fetch_optional(&self.app.db)
        .await?
        .ok_or_else(|| {
            conflict("This project is not connected to GitHub. A project admin does that in Settings → GitHub.")
        })?;
        let repo = Repository {
            db: &self.app.db,
            project: self.project,
            revision,
            name: &repository,
        };
        // What it waits for: this sprint, or the newest open pull request of
        // this chat, or the pull request this very turn is going to open.
        let after = if start.after_merge {
            let found = sqlx::query_scalar::<_, Option<Uuid>>(
                "SELECT coalesce(r.sprint_run,
                    (SELECT granting_sprint(p.run_id) FROM pull_requests p JOIN runs w ON w.id=p.run_id
                     WHERE w.conversation_id=r.conversation_id AND p.state='open' ORDER BY p.created_at DESC LIMIT 1),
                    CASE WHEN r.kind<>'ask' THEN r.id END)
                 FROM runs r WHERE r.id=$1",
            )
            .bind(self.run)
            .fetch_one(&self.app.db)
            .await?;
            Some(found.ok_or_else(|| {
                bad("No open pull request of this chat waits for a merge. Leave out --after-merge to release what is merged.")
            })?)
        } else {
            None
        };
        // Private details are replaced when the notes are sent.
        let checker = Checker::load(&repo).await.map_err(|e| conflict(&e))?;
        let (private, found): (Vec<_>, Vec<_>) = checker
            .text("release notes", notes)
            .into_iter()
            .partition(|f| f.stand_in.is_some());
        if !private.is_empty() {
            changed.push("private details are replaced");
        }
        if !found.is_empty() {
            return Err(bad(&boundary::refused(&found)));
        }
        let mut tx = self.app.db.begin().await?;
        sqlx::query("SELECT FROM projects WHERE id=$1 FOR UPDATE")
            .bind(self.project)
            .execute(&mut *tx)
            .await?;
        if let Some((active, public)) = sqlx::query_as::<_, (String, bool)>(
            "SELECT version,status='published' FROM releases WHERE project_id=$1
             AND (status IN ('waiting','running','held') OR (status='published' AND version=$2 AND repository=$3))
             ORDER BY status='published' LIMIT 1",
        )
        .bind(self.project)
        .bind(&version)
        .bind(&repository)
        .fetch_optional(&mut *tx)
        .await?
        {
            return Err(conflict(&if public {
                format!("{active} is published already. Choose the next version.")
            } else {
                format!("Release {active} is under way. Stop it first to start another.")
            }));
        }
        // A try at this version that failed before anyone could see it goes.
        sqlx::query(
            "UPDATE releases SET cancel_requested=true WHERE project_id=$1 AND version=$2 AND status='failed'
             AND step NOT IN ('compare','done')",
        )
        .bind(self.project)
        .bind(&version)
        .execute(&mut *tx)
        .await?;
        let id = sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO releases(project_id,login,run_id,conversation_id,version,notes,prerelease,deploys,
                asked_commit,after_sprint,repository,grant_id)
             SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,grant_id FROM members
             WHERE project_id=$1 AND login=$2
             RETURNING id",
        )
        .bind(self.project)
        .bind(&self.login)
        .bind(self.run)
        .bind(self.conversation)
        .bind(&version)
        .bind(notes)
        .bind(start.prerelease.unwrap_or(version.contains('-')))
        .bind(start.deploys)
        .bind(commit)
        .bind(after)
        .bind(&repository)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(denied)?;
        if start.all_tests {
            results::run_all(&worker::folder(&self.app, id)).map_err(|e| {
                eprintln!("Could not note that a release runs all tests: {e}");
                conflict("The server could not note --all-tests. Nothing was started. Try again.")
            })?;
        }
        tx.commit().await?;
        self.app
            .changed_in(What::project(self.project).on(About::Releases));
        worker::poke();
        let mut view = one(&self.app, id, &self.login).await?.view(&self.login);
        if !changed.is_empty() {
            view["note"] = json!(format!("In the notes, {}.", changed.join(" and ")));
        }
        Ok(view)
    }
}
