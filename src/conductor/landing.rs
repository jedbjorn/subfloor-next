//! The sprint's own branch: approved units land on it, one commit each, and
//! what waits for them starts from there. Local Git only, so this is the same
//! with and without GitHub. Once every unit is on it, the sprint's run takes
//! the whole as its candidate (`crate::delivery::branch`).
//!
//! Nothing here judges anything. Two units that changed the same file go back
//! to REV together, and what does not merge goes to DEV first, both on the
//! unit's own run. One that cannot land holds up only what needs it.
use super::parallel::{self, Due};
use crate::{App, delivery::Plan, runner, runner::branch};
use anyhow::{Context, Result};
use sqlx::types::Json;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// An approved unit to land.
pub(super) struct Unit {
    pub(super) item: i64,
    pub(super) unit: i32,
    pub(super) run: Uuid,
}

/// Do what is due for a sprint with a branch of its own.
pub(super) async fn tend(app: &App, id: Uuid, due: Due) -> Result<()> {
    if due.start.is_empty() && due.report.is_none() && !due.conclude && due.land.is_empty() {
        return Ok(());
    }
    if due.report == Some(false) && due.start.is_empty() && due.land.is_empty() {
        super::advance_one(app, id).await?;
        return Ok(());
    }
    crate::worktrees::open_for(app, id).await?;
    let project = parallel::project(app, id).await?;
    let (repo, own) = (
        PathBuf::from(&project.path),
        PathBuf::from(&project.worktree),
    );
    let base = runner::base_revision(&repo, &own).await?;
    let mut tip = tip(app, id, &repo, &base).await?;
    let mut landed = false;
    for unit in &due.land {
        match land(app, id, unit, &repo, &tip).await {
            Ok(Some(next)) => {
                tip = next;
                landed = true;
            }
            Ok(None) => {}
            // The other units go on. The next look tries this one again.
            Err(error) => {
                eprintln!("Unit {} of {id} did not land: {error:#}", unit.unit);
                let line = format!("Unit {} cannot join: {error:#}", unit.unit);
                let line: String = line.chars().take(240).collect();
                parallel::say(app, id, &line).await?;
            }
        }
    }
    let seen: String = sqlx::query_scalar("SELECT clock_timestamp()::text")
        .fetch_one(&app.db)
        .await?;
    for unit in &due.start {
        parallel::start(app, id, *unit, project.id, &repo, &tip, &seen).await?;
    }
    if landed {
        // Their rows say so now: what waited for them is due next.
        parallel::wake();
        return Ok(());
    }
    if due.report == Some(true) {
        branch::show(&own, &base, &tip).await?;
    }
    if due.conclude {
        let tree = branch::tree_of(&repo, &tip).await?;
        let mut tx = app.db.begin().await?;
        let Some((mut plan, owner, _, false)) = parallel::open(&mut tx, id).await? else {
            return Ok(());
        };
        let waits: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM work_items WHERE run_id=$1 AND state<>'done')",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if waits {
            return Ok(());
        }
        plan.join(&base, &tip, tree);
        sqlx::query("UPDATE runs SET delivery=$2,progress='Every unit landed. Joining them for the check.' WHERE id=$1")
            .bind(id)
            .bind(Json(&plan))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        app.private_changed(&owner);
    }
    if due.report.is_some() || due.conclude {
        super::advance_one(app, id).await?;
    }
    Ok(())
}

/// Where the branch is. The first look opens it on what PLN planned from:
/// the sprint's base, with the edits its checkout already held.
async fn tip(app: &App, id: Uuid, repo: &Path, base: &str) -> Result<String> {
    let (tip, Json(plan)) = sqlx::query_as::<_, (Option<String>, Json<Plan>)>(
        "SELECT sprint_branch,delivery FROM runs WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    if let Some(tip) = tip {
        return Ok(tip);
    }
    let planned = plan.planned_tree().context("The sprint has no plan")?;
    let tip = branch::commit(repo, base, planned, "What the sprint starts from").await?;
    branch::keep(repo, id, &tip).await?;
    sqlx::query("UPDATE runs SET sprint_branch=$2 WHERE id=$1 AND sprint_branch IS NULL")
        .bind(id)
        .bind(&tip)
        .execute(&app.db)
        .await?;
    Ok(tip)
}

/// Put one approved unit on the branch at `tip` and say where the branch is
/// then. None when the unit goes back to work first, or moved on meanwhile.
async fn land(app: &App, id: Uuid, unit: &Unit, repo: &Path, tip: &str) -> Result<Option<String>> {
    let (Json(plan), title) = sqlx::query_as::<_, (Json<Plan>, String)>(
        "SELECT r.delivery,w.title FROM runs r JOIN work_items w ON w.unit_run=r.id
         WHERE r.id=$1 AND w.id=$2 AND r.status='verified'",
    )
    .bind(unit.run)
    .bind(unit.item)
    .fetch_one(&app.db)
    .await?;
    let (from, tree) = plan
        .approved_tree()
        .context("its approval is not on record")?;
    let joined = if from == tip {
        tree.to_owned()
    } else {
        match runner::merged_onto(repo, from, tree, tip).await? {
            // The branch holds all of it already.
            None => branch::tree_of(repo, tip).await?,
            Some(merge) if merge.conflicts.is_empty() && merge.both.is_empty() => merge.tree,
            Some(merge) => {
                crate::delivery::branch::rejoin(app, unit.run, tip, tree, merge).await?;
                return Ok(None);
            }
        }
    };
    let title = crate::labels::single_line(&title);
    let next = branch::commit(repo, tip, &joined, &format!("Unit {} · {title}", unit.unit)).await?;
    branch::keep(repo, id, &next).await?;
    let mut tx = app.db.begin().await?;
    // The approval still stands for exactly this tree, and nobody cancelled.
    let still = sqlx::query(
        "UPDATE runs s SET sprint_branch=$4 FROM runs r
         WHERE s.id=$1 AND s.sprint_branch=$3 AND NOT s.cancel_requested
           AND r.id=$2 AND r.status='verified' AND r.delivery#>>'{rounds,-1,tree}'=$5",
    )
    .bind(id)
    .bind(unit.run)
    .bind(tip)
    .bind(&next)
    .bind(tree)
    .execute(&mut *tx)
    .await?;
    let row =
        sqlx::query("UPDATE work_items SET landed=$3 WHERE id=$1 AND unit_run=$2 AND NOT skipped")
            .bind(unit.item)
            .bind(unit.run)
            .bind(&next)
            .execute(&mut *tx)
            .await?;
    if still.rows_affected() == 0 || row.rows_affected() == 0 {
        return Ok(None);
    }
    tx.commit().await?;
    Ok(Some(next))
}
