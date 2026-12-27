//! Optional, operator-owned evidence for an independently integrated commit.
//! No changes to the approval, chat, report, model budget or job wake state.
mod worker;
use crate::{
    Api, App,
    auth::Operator,
    bad, conflict, missing,
    runner::{
        acceptance::{self, Head},
        checks,
    },
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;
pub(crate) use worker::{authorized, next, recover};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/runs/{id}/acceptance", get(show).post(start))
        .route("/api/runs/{id}/acceptance/cancel", post(cancel))
        .route("/api/runs/{id}/acceptance/decision", post(decide))
}

const CHANGED: &str =
    "The handoff, Git checkout or dev settings changed. Refresh and confirm again.";
const BUSY: &str = "Wait for the other work on this dev machine to finish.";

#[derive(sqlx::FromRow)]
struct Source {
    project_id: Uuid,
    machine_id: Uuid,
    path: String,
    source: Value,
    paused: bool,
    paired: bool,
    maintenance: bool,
}

fn mismatch(head: Option<&Head>, source: &Value) -> Option<&'static str> {
    match head {
        None => Some(
            "Cannot read the committed HEAD and reviewed base. Check the registered project checkout and its local Git objects.",
        ),
        Some(h) if source["base"] == h.commit => {
            Some("Integrate the reviewed change in the registered project checkout first.")
        }
        Some(h) if !h.descendant => {
            Some("The local commit does not descend from the reviewed base.")
        }
        Some(h) if source["tree"] != h.tree => Some(
            "The integrated tree differs from the approved tree. Review the changed code first.",
        ),
        _ => None,
    }
}

// Git and runner processes run outside transactions. Lock the authorities
// in the same order used for project and PR edits, then read a fresh snapshot.
async fn lock(db: &mut PgConnection, run: Uuid, login: &str) -> sqlx::Result<()> {
    sqlx::query("SELECT 1 FROM runs r JOIN conversations c ON r.conversation_id=c.id
        JOIN projects p ON p.id=c.project_id JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
        JOIN machine_maintenance s ON s.machine_id=p.machine_id
        WHERE r.id=$1 AND c.owner_login=$2 FOR SHARE OF p,m,c,s FOR UPDATE OF r")
        .bind(run).bind(login).fetch_one(db).await?;
    Ok(())
}

struct Preview<'a> {
    tx: Transaction<'a, Postgres>,
    binding: Source,
    view: Value,
}

// Keep the full script binding for comparisons and replay. Only the names
// of the additional commands belong in the operator's preview and history.
fn show_labels(target: &mut Value) -> Option<&'static str> {
    let named = target.as_object_mut()?.remove("named_checks")?;
    let verify = target["verify"].as_str().unwrap_or_default();
    match checks::labels(verify, &named) {
        Ok(labels) if !labels.is_empty() => {
            target["check_labels"] = json!(labels);
            None
        }
        _ => Some("Review and save the named checks in Configure Dev."),
    }
}

impl<'a> Preview<'a> {
    async fn read(app: &'a App, run: Uuid, login: &str) -> Api<Self> {
        let access = app.permissions.subscribe();
        let (path,base)=sqlx::query_as::<_,(String,String)>(
            "SELECT path,source->>'base' FROM acceptance_sources WHERE run_id=$1 AND login=$2 AND approved")
            .bind(run).bind(login).fetch_one(&app.db).await?;
        let head = acceptance::head(&path, &base).await;
        let mut tx = app.db.begin().await?;
        lock(&mut tx, run, login).await?;
        let binding = sqlx::query_as::<_, Source>(
            "SELECT * FROM acceptance_sources WHERE run_id=$1 AND login=$2 AND approved",
        )
        .bind(run)
        .bind(login)
        .fetch_one(&mut *tx)
        .await?;
        let source = &binding.source;
        if access.has_changed().unwrap_or(true) {
            return Err(missing());
        }
        if binding.path != path || source["base"] != base {
            return Err(conflict(CHANGED));
        }
        let commit = head.as_ref().map(|h| &h.commit);
        let target = &source["target"];
        let mut preview = target.clone();
        let invalid = show_labels(&mut preview);
        let github = &source["github"];
        let unavailable = mismatch(head.as_ref(), source).or_else(|| {
            if source.get("bot_pr").is_some() && binding.machine_id != crate::environments::HERE {
                Some("Use the local Linux dev target for a Dependabot PR candidate.")
            } else if binding.paused {
                Some("The active dev machine is paused.")
            } else if !binding.paired {
                Some("Check the active dev machine's Tailscale test tag and runner setup.")
            } else if target["verify"]
                .as_str()
                .is_none_or(|v| v.trim().is_empty())
            {
                Some("Save a check for the active dev environment first.")
            } else {
                invalid
            }
        });
        let busy = busy(&mut tx, binding.machine_id).await?;
        let current = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM acceptance_current WHERE run_id=$1 AND login=$2",
        )
        .bind(run)
        .bind(login)
        .fetch_optional(&mut *tx)
        .await?;
        let mut checks = sqlx::query_scalar::<_, Value>(include_str!("acceptance/history.sql"))
            .bind(run)
            .bind(login)
            .bind(source)
            .fetch_all(&mut *tx)
            .await?;
        for (i, c) in checks.iter_mut().enumerate() {
            let drift = c.as_object_mut().and_then(|row| row.remove("drift"));
            let passed = c["status"] == "passed";
            let stale = if !passed {
                None
            } else if i > 0 {
                Some("A newer check superseded this result.")
            } else if c["commit"] != json!(commit) {
                Some("The registered checkout no longer confirms this commit.")
            } else if c["target"] != *target {
                Some("The active dev target or saved checks changed.")
            } else if c["github"] != *github {
                Some("GitHub settings or the PR changed.")
            } else if unavailable.is_some() {
                unavailable
            } else if c["id"] != json!(current) {
                Some(
                    drift
                        .as_ref()
                        .and_then(Value::as_str)
                        .unwrap_or("The saved dev evidence changed."),
                )
            } else {
                None
            };
            c["current"] = json!(passed && stale.is_none());
            c["stale"] = json!(stale);
            show_labels(&mut c["target"]);
            // A successful preflight alone cannot stand for a second,
            // completed read. Keep its time and rows as historical data.
            if c["current"] != true && c["merge"]["ready"] == true {
                c["merge"]["ready"] = json!(false);
                c["merge"]["result"] = json!(if passed {
                    "Earlier GitHub result. Check the integrated commit again."
                } else {
                    "The final integration check is unconfirmed."
                });
            }
        }
        let latest = checks.first().unwrap_or(&Value::Null);
        let revision = format!(
            "{:x}",
            Sha256::digest(
                json!([
                    run,
                    source,
                    commit,
                    latest["id"],
                    latest["status"],
                    latest["decisions"][0]["id"]
                ])
                .to_string()
            )
        );
        let view = json!({"maintenance":binding.maintenance,"revision":revision,"commit":commit,"head_tree":head.as_ref().map(|h|&h.tree),
            "base":base,"tree":source["tree"],"target":preview,"github":github,
            "blocked":unavailable.or(busy.then_some(BUSY)),"checks":checks});
        Ok(Self { tx, binding, view })
    }

    async fn expect(&self, revision: &str, commit: &str) -> Api<()> {
        if self.view["revision"] != revision
            || self.view["commit"] != commit
            || !acceptance::still_head(&self.binding.path, commit).await
        {
            return Err(conflict(CHANGED));
        }
        Ok(())
    }

    async fn finish(self) -> Api {
        self.tx.commit().await?;
        Ok(Json(self.view))
    }
}

pub(crate) async fn busy(db: &mut PgConnection, machine: Uuid) -> sqlx::Result<bool> {
    // The setup or acceptance caller locks its maintenance row. A host
    // repair may be holding the same guest under its canonical name.
    let (canonical, busy) = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT coalesce((SELECT box_id FROM box_aliases WHERE machine_id=$1),$1),
        EXISTS(SELECT FROM machine_work WHERE machine_id=$1 OR machine_id IN (
            SELECT sibling.machine_id FROM box_aliases a JOIN box_aliases sibling USING(box_id)
            WHERE a.machine_id=$1))
        OR ($1=$2 AND EXISTS(SELECT FROM background_jobs WHERE state IN ('queued','running')))",
    )
    .bind(machine)
    .bind(crate::environments::HERE)
    .fetch_one(db)
    .await?;
    Ok(busy || crate::environments::boxes::lease::busy(canonical))
}

async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    Preview::read(&app, run, &login).await?.finish().await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    request_id: Uuid,
    revision: String,
    commit: String,
    number: Option<i32>,
}

async fn start(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
    Json(r): Json<Start>,
) -> Api {
    let mut p = Preview::read(&app, run, &login).await?;
    let replay = sqlx::query_scalar::<_, bool>(
        "SELECT revision=$3 AND commit_id=$4 AND number IS NOT DISTINCT FROM $5
        FROM acceptance_checks WHERE request_id=$1 AND run_id=$2 AND login=$6",
    )
    .bind(r.request_id)
    .bind(run)
    .bind(&r.revision)
    .bind(&r.commit)
    .bind(r.number)
    .bind(&login)
    .fetch_optional(&mut *p.tx)
    .await?;
    match replay {
        Some(true) => return p.finish().await,
        Some(false) => return Err(conflict("Request ID already used for a different check.")),
        None => {}
    }
    p.expect(&r.revision, &r.commit).await?;
    if let Some(reason) = p.view["blocked"].as_str() {
        return Err(conflict(reason));
    }
    if r.number
        .is_some_and(|n| n < 1 || p.view["github"]["repository"] == "")
        || (r.number.is_none() && p.view["github"]["ci"] == "required")
    {
        return Err(bad(
            "Use a positive PR number in the connected repository. Required CI needs a merged PR.",
        ));
    }
    if let (Some(number), Some(source)) = (r.number, p.binding.source.get("bot_pr")) {
        let source: crate::github::bot_pr::Source =
            serde_json::from_value(source.clone()).map_err(|_| conflict(CHANGED))?;
        source.allow(
            number,
            p.view["tree"].as_str().ok_or_else(|| conflict(CHANGED))?,
        )?;
    }
    // Serialize local work admission with background jobs. The shared FIFO
    // worker holds the sole execution slot through cleanup.
    if p.binding.machine_id == crate::environments::HERE {
        sqlx::query("SELECT pg_advisory_xact_lock(1820103371)")
            .execute(&mut *p.tx)
            .await?;
    }
    if busy(&mut p.tx, p.binding.machine_id).await? {
        return Err(conflict(BUSY));
    }
    let id = sqlx::query_scalar("INSERT INTO acceptance_checks(run_id,project_id,login,machine_id,request_id,revision,source,commit_id,number)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id")
        .bind(run).bind(p.binding.project_id).bind(&login).bind(p.binding.machine_id)
        .bind(r.request_id).bind(r.revision).bind(p.binding.source).bind(r.commit).bind(r.number)
        .fetch_one(&mut *p.tx).await?;
    p.tx.commit().await?;
    queue_changed(&app, &login, Some(id)).await?;
    Preview::read(&app, run, &login).await?.finish().await
}

/// Why the host's own integration check for a merge did not start.
pub(crate) enum NotQueued {
    /// Other work holds the dev machine: try again later.
    Busy,
    /// The preview says why, in the panel's own words.
    Blocked(String),
}

/// Queue the integration check for the commit the host merged and moved the
/// checkout to, as if the run's operator clicked Integration: the same
/// preview, rules and queue, with the merge as the request and the PR
/// number. Asking again with the same request returns the same check.
pub(crate) async fn queue_merged(
    app: &App,
    run: Uuid,
    login: &str,
    commit: &str,
    number: i32,
    request: Uuid,
) -> Result<Uuid, NotQueued> {
    let blocked = |e: crate::ApiError| NotQueued::Blocked(e.1);
    let mut p = Preview::read(app, run, login).await.map_err(blocked)?;
    if let Some(id) = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM acceptance_checks WHERE request_id=$1 AND run_id=$2 AND login=$3",
    )
    .bind(request)
    .bind(run)
    .bind(login)
    .fetch_optional(&mut *p.tx)
    .await
    .map_err(|e| blocked(e.into()))?
    {
        return Ok(id);
    }
    if p.view["commit"] != commit {
        return Err(NotQueued::Blocked(
            "The server checkout moved after the merge.".into(),
        ));
    }
    match p.view["blocked"].as_str() {
        Some(BUSY) => return Err(NotQueued::Busy),
        Some(reason) => return Err(NotQueued::Blocked(reason.into())),
        None => {}
    }
    let revision = p.view["revision"].as_str().unwrap_or_default().to_owned();
    let result: sqlx::Result<Option<Uuid>> = async {
        if p.binding.machine_id == crate::environments::HERE {
            sqlx::query("SELECT pg_advisory_xact_lock(1820103371)")
                .execute(&mut *p.tx)
                .await?;
        }
        if busy(&mut p.tx, p.binding.machine_id).await? {
            return Ok(None);
        }
        let id = sqlx::query_scalar("INSERT INTO acceptance_checks(run_id,project_id,login,machine_id,request_id,revision,source,commit_id,number)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING id")
            .bind(run).bind(p.binding.project_id).bind(login).bind(p.binding.machine_id)
            .bind(request).bind(&revision).bind(&p.binding.source).bind(commit).bind(number)
            .fetch_one(&mut *p.tx).await?;
        Ok(Some(id))
    }
    .await;
    let id = match result {
        Ok(Some(id)) => id,
        Ok(None) => return Err(NotQueued::Busy),
        Err(e)
            if e.as_database_error()
                .is_some_and(|d| d.is_unique_violation()) =>
        {
            return Err(NotQueued::Busy);
        }
        Err(e) => return Err(blocked(e.into())),
    };
    p.tx.commit().await.map_err(|e| blocked(e.into()))?;
    let _ = queue_changed(app, login, Some(id)).await;
    Ok(id)
}

// A queued check only affects later positions. A running check holds the
// worker for everyone until it finishes, even after a stop request.
async fn queue_changed(app: &App, login: &str, queued_check: Option<Uuid>) -> sqlx::Result<()> {
    app.private_changed(login);
    let owners = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT c.owner_login FROM runs r
        JOIN conversations c ON c.id=r.conversation_id
        JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
        WHERE r.status='queued' AND r.kind<>'ask' AND c.owner_login<>$1
          AND ($2::uuid IS NULL OR (r.created_at,r.id)>=
              (SELECT created_at,id FROM acceptance_checks WHERE id=$2))",
    )
    .bind(login)
    .bind(queued_check)
    .fetch_all(&app.db)
    .await?;
    for owner in owners {
        app.private_changed(&owner);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cancel {
    id: Uuid,
}

async fn cancel(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
    Json(r): Json<Cancel>,
) -> Api {
    let cancelled = sqlx::query_scalar::<_, bool>(
        "UPDATE acceptance_checks a SET cancel_requested=true,
        detail=CASE WHEN status='queued' THEN 'Cancelled.' ELSE 'Stopping the dev check…' END,
        finished_at=CASE WHEN status='queued' THEN clock_timestamp() END,
        status=CASE WHEN status='queued' THEN 'cancelled' ELSE 'running' END
        FROM members m WHERE a.id=$1 AND a.run_id=$2 AND a.login=$3 AND m.project_id=a.project_id
        AND m.login=a.login AND a.status IN ('queued','running') RETURNING a.status='cancelled'",
    )
    .bind(r.id)
    .bind(run)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    if cancelled {
        queue_changed(&app, &login, Some(r.id)).await?;
    } else {
        app.private_changed(&login);
    }
    Preview::read(&app, run, &login).await?.finish().await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    id: Uuid,
    request_id: Uuid,
    revision: String,
    commit: String,
    decision: String,
}

async fn decide(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
    Json(r): Json<Decision>,
) -> Api {
    let mut p = Preview::read(&app, run, &login).await?;
    if !matches!(r.decision.as_str(), "needed" | "none" | "released") {
        return Err(bad("Choose an operator decision."));
    }
    let replay = sqlx::query_scalar::<_, bool>(
        "SELECT d.check_id=$3 AND d.commit_id=$4 AND d.revision=$5 AND d.decision=$6
        FROM acceptance_decisions d JOIN acceptance_checks a ON a.id=d.check_id
        WHERE d.request_id=$1 AND a.run_id=$2 AND d.login=$7",
    )
    .bind(r.request_id)
    .bind(run)
    .bind(r.id)
    .bind(&r.commit)
    .bind(&r.revision)
    .bind(&r.decision)
    .bind(&login)
    .fetch_optional(&mut *p.tx)
    .await?;
    match replay {
        Some(true) => return p.finish().await,
        Some(false) => {
            return Err(conflict(
                "Request ID already used for a different decision.",
            ));
        }
        None => {}
    }
    p.expect(&r.revision, &r.commit).await?;
    let latest = &p.view["checks"][0];
    if latest["id"] != json!(r.id) || latest["current"] != true {
        return Err(conflict("Confirm a current passing dev check first."));
    }
    if latest["decisions"][0]["decision"] == r.decision {
        return Err(conflict("This decision is already recorded."));
    }
    let id=sqlx::query_scalar::<_,Uuid>("INSERT INTO acceptance_decisions(check_id,login,request_id,revision,commit_id,decision)
        SELECT id,login,$2,$3,commit_id,$4 FROM acceptance_current WHERE id=$1 AND commit_id=$5 AND login=$6 RETURNING id")
        .bind(r.id).bind(r.request_id).bind(r.revision).bind(&r.decision).bind(r.commit).bind(&login)
        .fetch_optional(&mut *p.tx).await?.ok_or_else(||conflict(CHANGED))?;
    p.tx.commit().await?;
    if r.decision == "needed" && p.binding.maintenance && login == crate::auth::LOCAL {
        crate::maintenance::notify::finished(&app, run, Some(id));
    }
    app.private_changed(&login);
    Preview::read(&app, run, &login).await?.finish().await
}
