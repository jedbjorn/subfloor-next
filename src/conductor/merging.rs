//! Work that waits for its merge (`crate::delivery::merge`): say what it
//! waits on, and move it on once GitHub merged or closed its pull request.
//! Before the host merges, `up_to_date` compares it with the default branch.
use super::parallel;
use crate::{App, delivery::Plan, runner};
use anyhow::{Context, Result};
use sqlx::types::Json;
use std::path::Path;
use uuid::Uuid;

#[derive(sqlx::FromRow)]
struct Waiting {
    id: Uuid,
    owner: String,
    progress: String,
    number: Option<i32>,
    state: Option<String>,
    merge_wait: Option<String>,
    merged: bool,
    merge_sha: Option<String>,
    granted: bool,
    connected: bool,
    note: Option<String>,
}

impl Waiting {
    fn line(&self) -> String {
        match self.number {
            None => self
                .note
                .clone()
                .unwrap_or("Opening the pull request".into()),
            Some(number) if self.granted => {
                format!(
                    "#{number} {}",
                    parallel::merging(self.merge_wait.as_deref())
                )
            }
            Some(number) => format!("Waits for you to merge #{number}"),
        }
    }
}

/// One look at everything that waits for its merge.
pub(super) async fn look(app: &App) -> Result<()> {
    let waiting = sqlx::query_as::<_, Waiting>(
        "SELECT r.id,c.owner_login AS owner,r.progress,p.number,p.state,p.merge_wait,
            coalesce(p.state='merged' OR m.state='merged',false) AS merged,
            coalesce(m.merge_sha,p.head_sha) AS merge_sha,
            coalesce(EXISTS(SELECT FROM merge_grants g WHERE g.revoked_at IS NULL AND g.project_id=p.project_id
                AND (g.pr_id=p.id OR g.sprint_run_id=r.id)),false) AS granted,
            EXISTS(SELECT FROM github_projects b WHERE b.project_id=c.project_id AND b.repository<>'') AS connected,d.note
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         LEFT JOIN pull_requests p ON p.run_id=r.id LEFT JOIN merges m ON m.pull_request=p.id
         LEFT JOIN draft_pulls d ON d.run_id=r.id
         WHERE r.status='running' AND r.delivery->>'stage'='merging' AND NOT r.cancel_requested
         ORDER BY r.created_at",
    )
    .fetch_all(&app.db)
    .await?;
    for work in waiting {
        if let Err(error) = tend(app, &work).await {
            eprintln!("Could not move {} on after its merge: {error:#}", work.id);
        }
    }
    Ok(())
}

async fn tend(app: &App, work: &Waiting) -> Result<()> {
    if work.merged {
        let commit = work.merge_sha.as_deref().context("no merge commit")?;
        let line = format!("Merged #{}", work.number.unwrap_or_default());
        if ended(app, work, &line, "running", |plan| plan.merged_as(commit)).await? {
            super::advance_one(app, work.id).await?;
        }
        return Ok(());
    }
    if !work.connected && work.number.is_none() {
        // GitHub was disconnected before there was a pull request.
        let line = "REV approved. Preparing PLN closeout.";
        if ended(app, work, line, "running", Plan::nowhere_to_merge).await? {
            super::advance_one(app, work.id).await?;
        }
        return Ok(());
    }
    if work.state.as_deref() == Some("closed") {
        let line = format!(
            "#{} was closed without merging. Reply here to go on with it.",
            work.number.unwrap_or_default()
        );
        ended(app, work, &line, "blocked", Plan::not_merged).await?;
        return Ok(());
    }
    let line = work.line();
    if line != work.progress {
        sqlx::query(
            "UPDATE runs SET progress=$2 WHERE id=$1 AND status='running' AND delivery->>'stage'='merging'",
        )
        .bind(work.id)
        .bind(&line)
        .execute(&app.db)
        .await?;
        app.private_changed(&work.owner);
    }
    Ok(())
}

/// Record how the wait ended. False when the work moved on meanwhile.
async fn ended(
    app: &App,
    work: &Waiting,
    line: &str,
    status: &str,
    change: impl FnOnce(&mut Plan),
) -> Result<bool> {
    let mut tx = app.db.begin().await?;
    let Some(Json(mut plan)) = sqlx::query_scalar::<_, Json<Plan>>(
        "SELECT delivery FROM runs WHERE id=$1 AND status='running' AND NOT cancel_requested
           AND delivery->>'stage'='merging' FOR UPDATE",
    )
    .bind(work.id)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(false);
    };
    change(&mut plan);
    sqlx::query(
        "UPDATE runs SET delivery=$2,progress=$3,status=$4,
            finished_at=CASE WHEN $4='running' THEN finished_at ELSE clock_timestamp() END WHERE id=$1",
    )
    .bind(work.id)
    .bind(Json(&plan))
    .bind(line)
    .bind(status)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.private_changed(&work.owner);
    Ok(true)
}

/// Before the host merges this run's pull request: whether it still is what
/// was reviewed and verified. A default branch that moved in the same files
/// is brought in first, and the work is judged again; where GitHub wants the
/// branch current (`behind`), also without that. True when it went back.
pub(crate) async fn up_to_date(app: &App, run: Uuid, behind: bool) -> Result<bool> {
    let Json(plan) = sqlx::query_scalar::<_, Json<Plan>>("SELECT delivery FROM runs WHERE id=$1")
        .bind(run)
        .fetch_one(&app.db)
        .await?;
    let Some((base, _)) = plan.approved_tree().filter(|_| plan.one_branch()) else {
        return Ok(false);
    };
    let project = parallel::project(app, run).await?;
    let tip = parallel::default_branch(app, &project, base, &[]).await?;
    if tip == base || runner::follow::ancestor(Path::new(&project.path), &tip, base).await? {
        return Ok(false);
    }
    crate::delivery::sync::follow(app, run, Path::new(&project.path), &tip, behind).await
}
