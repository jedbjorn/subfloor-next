//! Two independent complete reads. Only a complete source can close an
//! absent item, and only two complete sources can authorize preparation.
use super::{Api, App, DbJson, Finding, Project, Task, Tx, Uuid, conflict, json, pr, stale};
use crate::github::{
    bot_pr::{Source, Verified},
    broker::Repository,
    dependabot::{self, Expected, Scan},
};
use anyhow::{Context, Result, ensure};
use tokio::sync::Semaphore;

pub(super) static READS: Semaphore = Semaphore::const_new(2);

pub(super) async fn scan(
    app: &App,
    project: Uuid,
    repository: &str,
    revision: i64,
    expected: Option<Expected<'_>>,
) -> Api<Scan> {
    let _slot = READS
        .acquire()
        .await
        .map_err(|_| conflict("Could not confirm the GitHub repository."))?;
    let repo = Repository {
        db: &app.db,
        project,
        name: repository,
        revision,
    };
    dependabot::scan(&repo, expected)
        .await
        .map_err(|_| conflict("Could not confirm the GitHub repository."))
}

// Interruptions leave explicit unknown coverage rather than a stale all-clear.
pub(super) async fn start(tx: &mut Tx<'_>, p: &Project) -> Api<()> {
    sqlx::query("UPDATE maintenance_projects SET revision=revision+1,checked_at=now(),alerts=false,prs=false
                 WHERE project_id=$1 RETURNING project_id")
        .bind(p.id).fetch_one(&mut **tx).await?;
    Ok(())
}

pub(super) struct Selection {
    item: Uuid,
    facts: Finding,
    pulls: Vec<Finding>,
}

pub(super) async fn selection(tx: &mut Tx<'_>, p: &Project, item: Uuid) -> Api<Selection> {
    if !p.complete {
        return Err(conflict("Sync both sources before selecting a fix."));
    }
    let facts=sqlx::query_scalar::<_,DbJson<Finding>>(
        "SELECT facts FROM maintenance_status WHERE id=$1 AND project_id=$2 AND repository=lower($3)
         AND source='alert' AND state IN ('open','blocked') AND facts->>'version' IS NOT NULL")
        .bind(item).bind(p.id).bind(&p.repository).fetch_optional(&mut **tx).await?.ok_or_else(stale)?.0;
    let pulls = sqlx::query_scalar::<_, DbJson<Vec<Finding>>>(
        "SELECT coalesce(jsonb_agg(facts ORDER BY number),'[]') FROM maintenance_items
        WHERE project_id=$1 AND repository=lower($2) AND source='pr' AND open",
    )
    .bind(p.id)
    .bind(&p.repository)
    .fetch_one(&mut **tx)
    .await?
    .0;
    Ok(Selection { item, facts, pulls })
}

impl Scan {
    pub(super) async fn save(&self, tx: &mut Tx<'_>, p: &Project) -> Api<()> {
        for (source, items) in [("alert", &self.alerts), ("pr", &self.pulls)] {
            let Some(items) = items else { continue };
            sqlx::query(
                "WITH seen AS (
                    INSERT INTO maintenance_items(project_id,repository,source,number,facts)
                    SELECT $1,lower($2),$3,(fact->>'number')::int,fact FROM jsonb_array_elements($4) fact
                    ON CONFLICT(project_id,repository,source,number) DO UPDATE
                        SET open=true,facts=excluded.facts,checked_at=now(),
                            hold=CASE WHEN maintenance_items.facts=excluded.facts THEN maintenance_items.hold END
                        RETURNING number
                )
                UPDATE maintenance_items SET open=false,checked_at=now(),hold=NULL
                WHERE project_id=$1 AND repository=lower($2) AND source=$3 AND open
                    AND number NOT IN (SELECT number FROM seen)")
                .bind(p.id).bind(&p.repository).bind(source).bind(json!(items)).execute(&mut **tx).await?;
        }
        if self.pulls.is_some() {
            // Reopening, or returning to an earlier head, cannot restore an
            // old green check. A fresh GET-only comparison remains available.
            sqlx::query(
                "UPDATE maintenance_attempts a SET stale_receipt=h.receipt->>'id'
                 FROM maintenance_items i, github_receipts h
                 WHERE a.project_id=$1 AND a.item_id=i.id AND i.source='pr'
                    AND i.repository=lower($2) AND (NOT i.open OR i.facts<>a.facts)
                    AND h.run_id=a.run_id AND h.receipt->'number'=a.facts->'number'
                    AND a.stale_receipt IS DISTINCT FROM h.receipt->>'id'",
            )
            .bind(p.id)
            .bind(&p.repository)
            .execute(&mut **tx)
            .await?;
        }
        if self.alerts.is_some() && self.pulls.is_some() {
            sqlx::query(
                "UPDATE maintenance_items SET covered_by=coalesce((SELECT array_agg(n::int ORDER BY n::int)
                     FROM jsonb_array_elements_text($3->number::text) n),'{}')
                 WHERE project_id=$1 AND repository=lower($2) AND source='alert' AND open",
            )
            .bind(p.id)
            .bind(&p.repository)
            .bind(json!(self.covered))
            .execute(&mut **tx)
            .await?;
        }
        sqlx::query(
            "UPDATE maintenance_projects SET revision=revision+1,alerts=$2,prs=$3,checked_at=now()
                     WHERE project_id=$1",
        )
        .bind(p.id)
        .bind(self.alerts.is_some())
        .bind(self.pulls.is_some())
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    pub(super) async fn prepare(
        &self,
        app: &App,
        tx: &mut Tx<'_>,
        p: &Project,
        request: Uuid,
        base: String,
        previous: Option<Selection>,
    ) -> Api<bool> {
        let (Some(alerts), Some(_)) = (&self.alerts, &self.pulls) else {
            return Err(conflict(
                "GitHub coverage is incomplete. Check access and sync again.",
            ));
        };
        let (item, facts) = if let Some(previous) = previous {
            // Only a pull request for this package that the person has not
            // seen yet changes what they chose.
            let covering = self.covering(previous.facts.number);
            if covering.iter().any(|pull| !previous.pulls.contains(pull))
                || !alerts.contains(&previous.facts)
            {
                return Err(conflict(
                    "The alert or its open PR changed. Review the latest items before preparing.",
                ));
            }
            (previous.item, previous.facts)
        } else {
            // An alert whose package an open pull request updates waits for
            // that one; the others go on.
            let next=sqlx::query_as::<_,(Uuid,DbJson<Finding>)>(
                "SELECT id,facts FROM maintenance_status s WHERE project_id=$1 AND repository=lower($2)
                   AND source='alert' AND state='open' AND facts->>'version' IS NOT NULL
                   AND EXISTS(SELECT FROM maintenance_items i WHERE i.id=s.id AND i.covered_by='{}')
                 ORDER BY array_position(ARRAY['critical','high','medium','low'],facts->>'severity'),number LIMIT 1")
                .bind(p.id).bind(&p.repository).fetch_optional(&mut **tx).await?;
            let Some((id, facts)) = next else {
                return Ok(false);
            };
            (id, facts.0)
        };
        let pulls = self.covering(facts.number);
        p.enqueue(app, tx, request, (item, facts), Task::Alert { base, pulls })
            .await?;
        Ok(true)
    }
}

#[derive(sqlx::FromRow)]
struct Pending {
    project_id: Uuid,
    repository: String,
    github_revision: i64,
    facts: DbJson<Finding>,
    pulls: DbJson<Vec<Finding>>,
    event_revision: Option<Uuid>,
    event_repository: Option<i64>,
    event_updated: Option<String>,
    path: String,
    bot_pr: Option<DbJson<Source>>,
    required_ci: bool,
}

// Re-read the same two sources at worker dispatch. This check is read-only
// even if the host restarted with a queued request. A mismatch needs a new
// operator decision, never a substitution or a fresh assignment.
pub(crate) async fn recheck(app: &App, run: Uuid) -> Result<Option<Verified>> {
    let p = sqlx::query_as::<_, Pending>(
        "SELECT a.project_id,g.repository,a.github_revision,a.facts,a.pulls,
             a.event_revision,a.event_repository,a.event_updated,p.path,g.ci='required' AS required_ci,
             nullif(r.delivery->'bot_pr','null'::jsonb) AS bot_pr
         FROM current_maintenance a JOIN github_projects g ON g.project_id=a.project_id
         JOIN projects p ON p.id=a.project_id JOIN runs r ON r.id=a.run_id
         WHERE a.run_id=$1 AND (a.event_updated IS NULL OR maintenance_event_fresh(a.event_updated::timestamptz))",
    )
    .bind(run)
    .fetch_optional(&app.db)
    .await?
    .context("Maintenance authorization changed.")?;
    let expected = match p.event_revision {
        Some(revision) => Some(Expected {
            revision,
            repository: p.event_repository.context("Missing approved repository.")?,
            number: p.facts.number,
            updated_at: p.event_updated.as_deref().context("Missing event date.")?,
            pull: p.bot_pr.as_ref().map(|b| (b.id, b.head.as_str())),
        }),
        None => None,
    };
    let verified = if let Some(source) = &p.bot_pr {
        let repo = Repository {
            db: &app.db,
            project: p.project_id,
            name: &p.repository,
            revision: p.github_revision,
        };
        let verified = pr::acquire(&repo, &p.path, p.required_ci, &p.facts, expected.as_ref())
            .await
            .map_err(anyhow::Error::msg)?;
        ensure!(
            verified.source == source.0,
            "The PR changed. Sync GitHub and review the current source."
        );
        Some(verified)
    } else {
        let scan = scan(
            app,
            p.project_id,
            &p.repository,
            p.github_revision,
            expected,
        )
        .await
        .map_err(|_| anyhow::anyhow!("Maintenance check unavailable."))?;
        ensure!(
            (p.event_revision.is_none() || scan.matched)
                && scan.pulls.is_some()
                && scan
                    .covering(p.facts.number)
                    .iter()
                    .all(|pull| p.pulls.contains(pull))
                && scan.alerts.is_some_and(|items| items.contains(&p.facts)),
            "Could not reconfirm this alert, or a PR for the same package opened. Sync maintenance and review the current items."
        );
        None
    };
    if let Some(revision) = p.event_revision {
        sqlx::query(
            "SELECT 1 FROM current_maintenance WHERE run_id=$1 AND event_revision=$2
            AND event_updated=$3 AND maintenance_event_fresh(event_updated::timestamptz)",
        )
        .bind(run)
        .bind(revision)
        .bind(p.event_updated)
        .fetch_optional(&app.db)
        .await?
        .context("This event expired or its authorization changed. Check the latest items.")?;
    }
    Ok(verified)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::Future,
        task::{Context, Waker},
    };

    #[tokio::test]
    async fn scan_waits_when_both_slots_are_busy() {
        let db = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy_with(sqlx::postgres::PgConnectOptions::new().host("server.example"));
        db.close().await;
        let app = crate::test_db::app(db);
        let first = READS.acquire().await.unwrap();
        let second = READS.acquire().await.unwrap();
        let mut queued = std::pin::pin!(scan(&app, Uuid::nil(), "example/repo", 1, None));
        assert!(
            queued
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        drop(first);
        let scan = queued.await.unwrap();
        assert!(scan.alerts.is_none() && scan.pulls.is_none());
        drop(second);
    }
}
