//! Reconfirm the original PR across paid steps and keep its last observation
//! separate from the independent local approval.
use super::{
    Settings,
    bot_pr::Source,
    broker::Repository,
    checks,
    compare::{self, Pin, Snapshot},
    invalidate, review,
};
use crate::{App, runner::acceptance};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sqlx::PgConnection;
use std::time::{Duration, SystemTime};
use tokio::{sync::Semaphore, time::timeout};
use uuid::Uuid;

const CHANGED: &str =
    "The PR, GitHub settings or maintenance authorization changed. Sync GitHub and check again.";

// Acquisition already confirmed the immutable source. Only the required
// keys under this precise project binding can authorize a paid assignment.
pub(crate) async fn bot_ready(repo: &Repository<'_>, source: &Source) -> bool {
    let Ok(policy) = sqlx::query_as::<_, Settings>(
        "SELECT revision,repository,ci,required,false AS can_edit,false AS can_bind
         FROM github_projects WHERE project_id=$1 AND revision=$2 AND repository=$3 AND ci='required'",
    )
    .bind(repo.project)
    .bind(repo.revision)
    .bind(repo.name)
    .fetch_one(repo.db).await else { return false };
    if policy.validate().is_err() || !repo.name.eq_ignore_ascii_case(&source.repository) {
        return false;
    }
    let (_, rows) = checks::collect(repo, &source.head, &policy.required).await;
    rows.iter().all(checks::Check::satisfied)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Boundary {
    Assessment,
    Dispatch,
    Completion,
}

#[derive(sqlx::FromRow)]
struct Binding {
    project_id: Uuid,
    path: String,
    event_updated: Option<String>,
    #[sqlx(flatten)]
    settings: Settings,
}

pub(crate) struct Observation {
    revision: i64,
    receipt: Value,
}

async fn lookup(repo: &Repository<'_>, settings: &Settings, pin: Pin<'_>) -> Snapshot {
    static READS: Semaphore = Semaphore::const_new(2);
    let ci = settings.ci != "off";
    let Ok(_slot) = READS.acquire().await else {
        return Snapshot::empty("unavailable", ci);
    };
    timeout(
        Duration::from_secs(25),
        compare::compare(repo, pin, ci, &settings.required),
    )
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

pub(crate) async fn observe(
    app: &App,
    run: Uuid,
    source: &Source,
    boundary: Boundary,
) -> Result<Observation> {
    let binding = sqlx::query_as::<_, Binding>(
        "SELECT a.project_id,p.path,a.event_updated,g.revision,g.repository,g.ci,g.required,
                false AS can_edit,false AS can_bind
         FROM current_maintenance a JOIN github_projects g ON g.project_id=a.project_id
         JOIN projects p ON p.id=a.project_id WHERE a.run_id=$1",
    )
    .bind(run)
    .fetch_optional(&app.db)
    .await?
    .context(CHANGED)?;
    let mut policy = binding.settings;
    ensure!(policy.validate().is_ok(), CHANGED);
    // Advisory checks are informational. Avoid unnecessary reads between
    // paid steps, when only blocking conditions matter.
    if boundary == Boundary::Dispatch && policy.ci == "advisory" {
        policy.ci = "off".into();
    }
    let repo = Repository {
        db: &app.db,
        project: binding.project_id,
        name: &policy.repository,
        revision: policy.revision,
    };
    let updated = binding
        .event_updated
        .as_deref()
        .filter(|_| boundary == Boundary::Assessment);
    let pin = Pin { source, updated };
    let snapshot = lookup(&repo, &policy, pin).await;
    let at_base = acceptance::still_head(&binding.path, &source.base).await;
    if boundary != Boundary::Completion {
        ensure!(
            at_base,
            "The registered checkout moved from the reviewed PR base."
        );
        ensure!(
            snapshot.ready,
            "Could not reconfirm the PR and required CI. Check the original PR and sync GitHub."
        );
        if let Some(date) = updated {
            sqlx::query(
                "SELECT 1 FROM current_maintenance WHERE run_id=$1
                AND event_updated=$2 AND maintenance_event_fresh(event_updated::timestamptz)",
            )
            .bind(run)
            .bind(date)
            .fetch_optional(&app.db)
            .await?
            .context(CHANGED)?;
        }
    }
    let mut receipt = receipt(snapshot, source.number, Uuid::new_v4());
    if !at_base {
        invalidate(&mut receipt);
    }
    Ok(Observation {
        revision: policy.revision,
        receipt,
    })
}

impl Observation {
    pub(crate) fn historical(mut self) -> Value {
        invalidate(&mut self.receipt);
        self.receipt
    }

    pub(crate) async fn publish(mut self, db: &mut PgConnection, run: Uuid) -> Result<()> {
        // The delivery transaction has locked the authorization and saved
        // the review fingerprint. Bind the observation to that same result.
        let login: String = sqlx::query_scalar(
            "SELECT c.owner_login FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$1",
        )
        .bind(run)
        .fetch_one(&mut *db)
        .await?;
        let approved = review(db, run, &login, true)
            .await
            .map_err(|_| anyhow::anyhow!(CHANGED))?;
        ensure!(
            approved.exact().is_some() && self.revision == approved.settings.revision,
            CHANGED
        );
        if !acceptance::still_head(&approved.path, &approved.base).await {
            invalidate(&mut self.receipt);
        }
        // From here the watcher follows it, until a person merged or closed it
        // on GitHub.
        let source = approved.exact().context(CHANGED)?;
        super::watch::theirs(db, run, source).await?;
        approved.save(db, run, &login, self.receipt).await?;
        Ok(())
    }
}
