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
    status: String,
    number: Option<i32>,
    state: Option<String>,
    merge_wait: Option<String>,
    merge_reason: Option<String>,
    wait_seconds: Option<f64>,
    merged: bool,
    merge_sha: Option<String>,
    granted: bool,
    on_hold: bool,
    /// The person answered one of its questions after the approval, and did
    /// not ask for this very merge.
    answered: bool,
    connected: bool,
    note: Option<String>,
    draft_pending: bool,
    merge_pending: bool,
}

impl Waiting {
    fn draft_waiting(&self) -> bool {
        self.draft_pending
            && self
                .note
                .as_deref()
                .is_some_and(|note| note.starts_with("Draft PR waiting · "))
    }

    fn line(&self, closed: bool) -> String {
        if self.on_hold {
            return "Paused · not merging".into();
        }
        if self.draft_waiting() && !closed {
            return self.note.clone().unwrap_or_default();
        }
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
                if self.merge_wait.as_deref() == Some("checks_running")
                    && self.wait_seconds.is_some_and(|elapsed| {
                        elapsed >= crate::github::watch::secs(crate::standstill::MERGE_WAIT)
                    })
                {
                    return format!("#{number} · Checks did not report in time");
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

const WAITING_SQL: &str = "WITH due AS (
        SELECT id FROM runs WHERE status='running' AND delivery->>'stage'='merging'
        UNION SELECT run_id FROM pull_requests WHERE state='open'
            AND merge_wait IN ('checks_running','behind','conflicted','github')
        UNION SELECT run_id FROM draft_pulls WHERE next_at IS NOT NULL AND wait_since IS NOT NULL
            AND note LIKE 'Draft PR waiting · %'
        UNION SELECT subject FROM standstills WHERE kind='merging_wait'
            AND (state='open' OR (state='answered' AND applied_at IS NULL))
    )
    SELECT r.id,c.owner_login AS owner,r.progress,r.status,p.number,p.state,p.merge_wait,p.merge_reason,
            extract(epoch FROM now()-CASE WHEN d.next_at IS NOT NULL AND d.note LIKE 'Draft PR waiting · %'
                THEN d.wait_since ELSE p.merge_wait_since END)::float8 AS wait_seconds,
            coalesce(p.state='merged' OR m.state='merged',false) AS merged,
            coalesce(m.merge_sha,p.head_sha) AS merge_sha,
            EXISTS(SELECT FROM merge_word(p)) AS granted,
            work_on_hold(r) AS on_hold,
            (p.id IS NULL OR p.state='open') AND m.id IS NULL AND unread_answer(r.id)
                AND NOT EXISTS(SELECT FROM merge_word(p) g WHERE g.pr_id=p.id) AS answered,
            EXISTS(SELECT FROM github_projects b WHERE b.project_id=c.project_id AND b.repository<>'') AS connected,d.note,
            d.next_at IS NOT NULL AS draft_pending,
            (p.merge_next_at IS NOT NULL OR coalesce(m.state='merging',false)) AS merge_pending
         FROM due JOIN runs r USING(id) JOIN conversations c ON c.id=r.conversation_id
         LEFT JOIN pull_requests p ON p.run_id=r.id LEFT JOIN merges m ON m.pull_request=p.id
         LEFT JOIN draft_pulls d ON d.run_id=r.id
         WHERE NOT r.cancel_requested AND ((r.status='running' AND r.delivery->>'stage'='merging')
            OR (r.status IN ('queued','running','verified')
                AND d.next_at IS NOT NULL AND d.note LIKE 'Draft PR waiting · %')
            OR EXISTS(SELECT FROM standstills s WHERE s.subject=r.id AND s.kind='merging_wait'
                    AND (s.state='open' OR (s.state='answered' AND s.applied_at IS NULL)))
            OR (r.status='verified' AND ((p.state='open' AND p.merge_wait IN ('checks_running','behind','conflicted','github')
                    AND EXISTS(SELECT FROM merge_word(p))))))
         ORDER BY r.created_at";

/// One look at everything that waits for its merge.
pub(super) async fn look(app: &App) -> Result<()> {
    let waiting = sqlx::query_as::<_, Waiting>(WAITING_SQL)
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
    if work.merged && work.status == "running" {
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
            return Ok(());
        }
    }
    if work.state.as_deref() == Some("closed") && work.status == "running" {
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
    let mut tx = app.db.begin().await?;
    sqlx::query("SELECT FROM runs WHERE id=$1 FOR UPDATE")
        .bind(work.id)
        .execute(&mut *tx)
        .await?;
    use crate::standstill::{self, MERGING};
    let answer = standstill::take(&mut tx, work.id, &MERGING).await?;
    match answer.as_deref() {
        Some("stop") => {
            sqlx::query(
                "UPDATE runs SET on_hold=true,progress='Paused · not merging'
                 WHERE id=$1 AND NOT cancel_requested AND
                   status IN ('queued','running','verified')",
            )
            .bind(work.id)
            .execute(&mut *tx)
            .await?;
            if work.number.is_none() || work.draft_waiting() {
                sqlx::query("UPDATE draft_pulls SET next_at=NULL,turn=turn+1 WHERE run_id=$1")
                    .bind(work.id)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
            app.private_changed_in(&work.owner, What::of(work.id).on(About::Github));
            return Ok(());
        }
        Some("go") => {
            if work.number.is_none() || work.draft_waiting() {
                crate::github::draft::again(&mut *tx, work.id).await?;
                sqlx::query("UPDATE draft_pulls SET wait_since=now() WHERE run_id=$1")
                    .bind(work.id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query(
                    "UPDATE pull_requests SET merge_next_at=now(),merge_wait_since=now()
                    WHERE run_id=$1 AND state='open'",
                )
                .bind(work.id)
                .execute(&mut *tx)
                .await?;
            }
            tx.commit().await?;
            crate::github::draft::wake();
            crate::github::merge::wake();
            return Ok(());
        }
        _ => {}
    }
    let waiting = work
        .wait_seconds
        .is_some_and(|age| age >= crate::github::watch::secs(standstill::MERGE_WAIT))
        && !work.on_hold
        && matches!(work.status.as_str(), "queued" | "running" | "verified")
        && !work.merged
        && work.state.as_deref() != Some("closed")
        && !closed
        && (matches!(
            work.merge_wait.as_deref(),
            Some("checks_running" | "behind" | "conflicted" | "github")
        ) || work.draft_waiting());
    let open = standstill::open(&mut tx, work.id, &MERGING).await?;
    if waiting {
        let why = if work.draft_waiting() {
            work.note
                .as_deref()
                .and_then(|note| note.strip_prefix("Draft PR waiting · "))
        } else {
            work.merge_reason.as_deref()
        }
        .unwrap_or("GitHub has not finished.");
        let card = MERGING.card(&line, why, "Other work continues.");
        standstill::raise(&mut tx, work.id, card).await?;
    } else {
        standstill::close(&mut tx, work.id, &MERGING).await?;
    }
    tx.commit().await?;
    if waiting {
        if !open || !work.progress.starts_with(&line) {
            app.private_changed_in(&work.owner, What::of(work.id).on(About::Github));
        }
        return Ok(());
    }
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
    crate::standstill::close(&mut tx, work.id, &crate::standstill::MERGING).await?;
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
            status: "running".into(),
            number: None,
            state: None,
            merge_wait: None,
            merge_reason: None,
            wait_seconds: None,
            merged: false,
            merge_sha: None,
            granted: false,
            on_hold: false,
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
        // Paused work, unit or sprint holds an allowed merge; the grant stays.
        work.on_hold = true;
        assert_eq!(work.line(false), "Paused · not merging");
        assert_eq!(work.line(true), "Paused · not merging");
        work.merge_wait = Some("checks_running".into());
        assert_eq!(work.line(false), "Paused · not merging");
        work.on_hold = false;
        assert_eq!(work.line(false), "#2 merges when its checks pass");
    }

    #[tokio::test]
    async fn merge_pause_waiting_query_carries_hold_and_line() -> anyhow::Result<()> {
        use crate::test_db::Cluster;
        let Some(cluster) = Cluster::start() else {
            eprintln!("merging pause test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await?;
        sqlx::raw_sql(
            "INSERT INTO operators(login) VALUES('example-owner');
             INSERT INTO projects(path,name,mode,dev,verify) VALUES('/home/example/m','Example','small','Local','true');
             INSERT INTO project_environments(project_id,machine_id,verify) SELECT id,machine_id,verify FROM projects;
             INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'example-owner','Example','DEV' FROM projects;
             INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,delivery,on_hold,progress)
                 SELECT id,'sprint','Example','Local','true','running','{\"stage\":\"merging\"}',false,'x' FROM conversations;
             INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,pushed_tree,state,draft,opened_by)
                 SELECT c.project_id,r.id,'example/repo',7,'sf/b7-merge',
                    'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','cccccccccccccccccccccccccccccccccccccccc',
                    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','open',false,'example-owner'
                 FROM runs r JOIN conversations c ON c.id=r.conversation_id;
             INSERT INTO merge_grants(project_id,kind,pr_id,repository,granted_by,via)
                 SELECT project_id,'pr',id,'example/repo','example-owner','button' FROM pull_requests;",
        )
        .execute(&db)
        .await?;
        let row = sqlx::query_as::<_, Waiting>(WAITING_SQL)
            .fetch_one(&db)
            .await?;
        assert!(row.granted && !row.on_hold);
        assert_eq!(row.line(false), "#7 is merging");

        sqlx::query("UPDATE runs SET on_hold=true")
            .execute(&db)
            .await?;
        let row = sqlx::query_as::<_, Waiting>(WAITING_SQL)
            .fetch_one(&db)
            .await?;
        assert!(row.granted && row.on_hold);
        assert_eq!(row.line(false), "Paused · not merging");

        sqlx::query("UPDATE runs SET on_hold=false")
            .execute(&db)
            .await?;
        let row = sqlx::query_as::<_, Waiting>(WAITING_SQL)
            .fetch_one(&db)
            .await?;
        assert!(!row.on_hold && row.line(false) == "#7 is merging");
        Ok(())
    }
}
