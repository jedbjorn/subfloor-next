//! Reconfirm the original PR across paid steps and keep its last observation
//! separate from the independent local approval.
use super::{
    Pin, Settings, bot_pr::Source, broker::Repository, checks, invalidate, lookup, receipt, review,
};
use crate::{Api, App, bad, runner::acceptance};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

const CHANGED: &str =
    "The PR, GitHub settings or maintenance authorization changed. Sync GitHub and check again.";

impl Source {
    pub(crate) fn allow(&self, number: i32, tree: &str) -> Api<()> {
        if self.tree == tree && self.number != number {
            return Err(bad("Use the original Dependabot PR for this exact source."));
        }
        if self.tree != tree && self.number == number {
            return Err(bad(
                "The local repair differs from the original PR. Use a separate PR for the repaired tree.",
            ));
        }
        Ok(())
    }
}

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
    let snapshot = lookup(
        &repo,
        source.number,
        &source.base,
        &source.tree,
        &policy,
        Some(pin),
    )
    .await;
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
        let mut approved = review(db, run, &login, true)
            .await
            .map_err(|_| anyhow::anyhow!(CHANGED))?;
        ensure!(
            approved.exact().is_some() && self.revision == approved.settings.revision,
            CHANGED
        );
        if !acceptance::still_head(&approved.path, &approved.base).await {
            invalidate(&mut self.receipt);
        }
        approved.save(db, run, &login, self.receipt).await?;
        Ok(())
    }
}
