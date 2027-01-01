//! Work that waits for its merge (`crate::delivery::merge`): say what it
//! waits on, and move it on once GitHub merged or closed its pull request.
//! Before the host merges, `up_to_date` compares it with the default branch.
use super::parallel;
use crate::{
    App,
    changes::{About, What},
    delivery::{Plan, sync::Follow},
    runner,
};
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
    /// The person answered one of its questions after the approval, and did
    /// not ask for this very merge.
    answered: bool,
    connected: bool,
    note: Option<String>,
    draft_pending: bool,
    merge_pending: bool,
}

impl Waiting {
    fn line(&self, closed: bool) -> String {
        match self.number {
            None if closed && self.draft_pending => crate::vault::wait_line(&self.owner).into(),
            None => self
                .note
                .clone()
                .unwrap_or("Opening the pull request".into()),
            Some(number) if self.granted => {
                if let Some(why) = self.merge_wait.as_deref().and_then(yours) {
                    return format!("#{number} waits for you to merge it: {why}");
                }
                if closed && self.merge_pending {
                    return crate::vault::wait_line(&self.owner).into();
                }
                format!("#{number} {}", merging(self.merge_wait.as_deref()))
            }
            Some(number) => format!("Waits for you to merge #{number}"),
        }
    }
}

/// What a pull request the person already allowed to merge waits on.
fn merging(wait: Option<&str>) -> &'static str {
    match wait {
        Some("checks_running") => "merges when its checks pass",
        Some("checks_failed") => "waits: checks failed",
        Some("approval" | "blocked") => "waits for approval on GitHub",
        Some("conflicted") => "conflicts with the default branch",
        Some("behind") => "is behind the default branch",
        Some("rule" | "refused") => "waits: GitHub refused the merge",
        Some("head_moved" | "approval_changed") => "waits: it changed since the review",
        Some("binding" | "authority") => "waits: the merge permission ended",
        _ => "is merging",
    }
}

/// Why a merge that was allowed needs the person's own click after all.
fn yours(wait: &str) -> Option<&'static str> {
    match wait {
        "overlaps" => Some("the default branch changed the same files since the review"),
        "answered" => Some("your answer came after the review"),
        _ => None,
    }
}

/// One look at everything that waits for its merge.
pub(super) async fn look(app: &App) -> Result<()> {
    let waiting = sqlx::query_as::<_, Waiting>(
        "SELECT r.id,c.owner_login AS owner,r.progress,p.number,p.state,p.merge_wait,
            coalesce(p.state='merged' OR m.state='merged',false) AS merged,
            coalesce(m.merge_sha,p.head_sha) AS merge_sha,
            EXISTS(SELECT FROM merge_word(p)) AS granted,
            p.state='open' AND m.id IS NULL AND unread_answer(r.id)
                AND NOT EXISTS(SELECT FROM merge_word(p) g WHERE g.pr_id=p.id) AS answered,
            EXISTS(SELECT FROM github_projects b WHERE b.project_id=c.project_id AND b.repository<>'') AS connected,d.note,
            d.next_at IS NOT NULL AS draft_pending,
            (p.merge_next_at IS NOT NULL OR coalesce(m.state='merging',false)) AS merge_pending
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         LEFT JOIN pull_requests p ON p.run_id=r.id LEFT JOIN merges m ON m.pull_request=p.id
         LEFT JOIN draft_pulls d ON d.run_id=r.id
         WHERE r.status='running' AND r.delivery->>'stage'='merging' AND NOT r.cancel_requested
         ORDER BY r.created_at",
    )
    .fetch_all(&app.db)
    .await?;
    let closed = crate::vault::closed().await;
    for work in waiting {
        if let Err(error) = tend(app, &work, closed).await {
            eprintln!("Could not move {} on after its merge: {error:#}", work.id);
        }
    }
    Ok(())
}

async fn tend(app: &App, work: &Waiting, closed: bool) -> Result<()> {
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
    if work.answered && crate::delivery::sync::answered(app, work.id).await? {
        return Ok(());
    }
    let line = work.line(closed);
    if line != work.progress {
        sqlx::query(
            "UPDATE runs SET progress=$2 WHERE id=$1 AND status='running' AND delivery->>'stage'='merging'",
        )
        .bind(work.id)
        .bind(&line)
        .execute(&app.db)
        .await?;
        app.private_changed_in(&work.owner, What::of(work.id).on(About::Github));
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
    // The project's admins could merge it too.
    app.changed_in(What::of(work.id).on(About::Github));
    Ok(true)
}

/// Before the host merges this run's pull request: whether it still is what
/// was reviewed and verified. A default branch that moved in the same files
/// is brought in first, and the work is judged again; where GitHub wants the
/// branch current (`behind`), also without that.
pub(crate) async fn up_to_date(app: &App, run: Uuid, behind: bool) -> Result<Follow> {
    let Json(plan) = sqlx::query_scalar::<_, Json<Plan>>("SELECT delivery FROM runs WHERE id=$1")
        .bind(run)
        .fetch_one(&app.db)
        .await?;
    let Some((base, _)) = plan.approved_tree().filter(|_| plan.one_branch()) else {
        return Ok(Follow::Clean);
    };
    let project = parallel::project(app, run).await?;
    let tip = parallel::default_branch(app, &project, base, &[]).await?;
    if tip == base || runner::follow::ancestor(Path::new(&project.path), &tip, base).await? {
        return Ok(Follow::Clean);
    }
    crate::delivery::sync::follow(app, run, Path::new(&project.path), &tip, behind).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_vault_explains_pending_publication() {
        let mut work = Waiting {
            id: Uuid::nil(),
            owner: crate::auth::LOCAL.into(),
            progress: String::new(),
            number: None,
            state: None,
            merge_wait: None,
            merged: false,
            merge_sha: None,
            granted: false,
            answered: false,
            connected: true,
            note: None,
            draft_pending: true,
            merge_pending: false,
        };
        assert_eq!(work.line(true), crate::vault::WAITS);
        assert_eq!(work.line(false), "Opening the pull request");
        work.owner = "member@example.test".into();
        work.number = Some(2);
        assert_eq!(work.line(true), "Waits for you to merge #2");
        work.granted = true;
        work.merge_pending = true;
        assert_eq!(work.line(true), crate::vault::MEMBER_WAITS);
        assert_eq!(work.line(false), "#2 is merging");
    }
}
