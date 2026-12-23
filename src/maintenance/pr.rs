//! An explicit selection authorizes one read of the exact PR from the
//! owner's last sync. Alert coverage has no bearing on the proof.
use super::{Api, App, DbJson, Finding, Project, Request, Task, Tx, Uuid, bad, dashboard, stale};
use crate::github::{
    self,
    bot_pr::{self, Verified},
    broker::Repository,
    dependabot::Expected,
};

impl Project {
    pub(super) fn require_local(&self) -> Api<()> {
        if !self.pr_local {
            return Err(bad(
                "Use the local Linux dev target to verify a Dependabot PR.",
            ));
        }
        Ok(())
    }

    pub(super) fn repository<'a>(&'a self, app: &'a App) -> Repository<'a> {
        Repository {
            db: &app.db,
            project: self.id,
            name: &self.repository,
            revision: self.github_revision,
        }
    }
}

pub(super) async fn acquire(
    repo: &Repository<'_>,
    path: &str,
    required_ci: bool,
    facts: &Finding,
    expected: Option<&Expected<'_>>,
) -> Result<Verified, &'static str> {
    let (Some(id), Some(repository)) = (facts.pull_id, facts.repository_id) else {
        return Err("Sync GitHub to confirm the PR and repository IDs.");
    };
    let verified = bot_pr::acquire(repo, path.as_ref(), facts.number, expected).await?;
    let pr = &verified.source;
    if id != pr.id
        || repository != pr.repository_id
        || facts.base.as_ref() != Some(&pr.base)
        || facts.head.as_ref() != Some(&pr.head)
    {
        return Err("The PR changed. Sync GitHub and review the current source.");
    }
    if required_ci && !github::bot_ready(repo, pr).await {
        return Err("Confirm the required GitHub checks on this PR head and try again.");
    }
    Ok(verified)
}

pub(super) async fn manual(app: &App, mut tx: Tx<'_>, p: &Project, r: &Request, item: Uuid) -> Api {
    p.require_local()?;
    let facts = sqlx::query_scalar::<_, DbJson<Finding>>(
        "SELECT i.facts FROM maintenance_status i JOIN maintenance_projects s USING(project_id)
        WHERE i.id=$1 AND i.project_id=$2 AND i.repository=lower($3) AND s.checked_at IS NOT NULL
            AND i.source='pr' AND i.state IN ('open','blocked')",
    )
    .bind(item)
    .bind(p.id)
    .bind(&p.repository)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(stale)?
    .0;
    // Consume this request before network I/O. Preserve sync coverage.
    sqlx::query("UPDATE maintenance_projects SET revision=revision+1 WHERE project_id=$1")
        .bind(p.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let source = acquire(&p.repository(app), &p.path, p.required_ci, &facts, None).await;
    let mut tx = app.db.begin().await?;
    let now = Project::lock(&mut tx, p.id, &p.actor).await?;
    now.expect(r, 1)?;
    if now.policy != p.policy {
        return Err(stale());
    }
    sqlx::query("UPDATE maintenance_items SET hold=$2 WHERE id=$1")
        .bind(item)
        .bind(source.as_ref().err())
        .execute(&mut *tx)
        .await?;
    let admitted = source.is_ok();
    if let Ok(verified) = source {
        now.enqueue(
            app,
            &mut tx,
            r.request_id,
            (item, facts),
            Task::Verify(Box::new(verified.source)),
        )
        .await?;
    }
    tx.commit().await?;
    if admitted {
        app.changed();
    } else {
        app.private_changed(&p.actor);
    }
    dashboard(app, &p.actor).await
}
