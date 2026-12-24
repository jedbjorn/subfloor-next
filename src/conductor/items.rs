//! Each unit of a planned sprint is a row of its own: its state, round,
//! prerequisites, conversation and worktree, base and approved tree, and the
//! DEV session it ended with. The envelope's record keeps a copy of the
//! units for display, written in the same transaction; the rows are what
//! the steps read back.
use crate::delivery::Unit;
use anyhow::Result;
use sqlx::types::Json;
use uuid::Uuid;

#[derive(sqlx::FromRow)]
pub(crate) struct Row {
    pub unit: i32,
    pub position: i32,
    pub title: String,
    pub task: String,
    pub verify: String,
    pub kind: String,
    pub requires: Vec<i32>,
    pub state: String,
    pub base: Option<String>,
    pub before_tree: Option<String>,
    pub after_tree: Option<String>,
    pub summary: Option<String>,
    pub developer: Option<Json<crate::models::Lead>>,
    pub route_reason: Option<String>,
    pub session_id: Option<Uuid>,
    pub resumed: bool,
    pub fresh: bool,
    pub on_hold: bool,
    pub skipped: bool,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
}

/// The units of this work from their rows, in PLN's order of the array.
/// None when the work has no rows: a single-unit delivery, or a record from
/// before units had rows (its copy in the record stands).
pub(crate) async fn load<'e>(
    db: impl sqlx::PgExecutor<'e>,
    run: Uuid,
) -> Result<Option<Vec<Unit>>> {
    let rows = sqlx::query_as::<_, Row>(
        "SELECT unit,position,title,task,verify,kind,requires,state,base,before_tree,after_tree,summary,
            developer,route_reason,session_id,resumed,fresh,on_hold,skipped,started_ms,ended_ms
         FROM work_items WHERE run_id=$1 ORDER BY unit",
    )
    .bind(run)
    .fetch_all(db)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(rows.into_iter().map(Unit::from_row).collect()))
}

/// Write every unit's row with the envelope's record, inside its transaction.
/// Its place is the row's own: a step that runs may hold an older order.
/// Side by side, the units that build have runs of their own and their rows
/// belong to `parallel`: here they are only created.
pub(crate) async fn sync(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: Uuid,
    units: &[Unit],
    round: usize,
    side_by_side: bool,
) -> Result<()> {
    for unit in units {
        let row = unit.row();
        sqlx::query(
            "INSERT INTO work_items(run_id,unit,position,title,task,kind,requires,state,round,
                conversation_id,worktree,base,before_tree,after_tree,summary,developer,route_reason,
                session_id,resumed,fresh,started_ms,ended_ms,verify)
             SELECT r.id,$2,$3,$4,$5,$6,$7,$8,$9,r.conversation_id,r.worktree,$10,$11,$12,$13,$14,$15,
                $16,$17,$18,$19,$20,$22 FROM runs r WHERE r.id=$1
             ON CONFLICT (run_id,unit) DO UPDATE SET state=EXCLUDED.state,
                round=EXCLUDED.round,worktree=EXCLUDED.worktree,base=EXCLUDED.base,
                before_tree=EXCLUDED.before_tree,after_tree=EXCLUDED.after_tree,summary=EXCLUDED.summary,
                developer=EXCLUDED.developer,route_reason=EXCLUDED.route_reason,
                session_id=EXCLUDED.session_id,resumed=EXCLUDED.resumed,fresh=EXCLUDED.fresh,
                started_ms=EXCLUDED.started_ms,ended_ms=EXCLUDED.ended_ms
             WHERE NOT $21 OR work_items.kind='report'",
        )
        .bind(run)
        .bind(row.unit)
        .bind(row.position)
        .bind(&row.title)
        .bind(&row.task)
        .bind(&row.kind)
        .bind(&row.requires)
        .bind(&row.state)
        .bind(round as i32)
        .bind(&row.base)
        .bind(&row.before_tree)
        .bind(&row.after_tree)
        .bind(&row.summary)
        .bind(&row.developer)
        .bind(&row.route_reason)
        .bind(row.session_id)
        .bind(row.resumed)
        .bind(row.fresh)
        .bind(row.started_ms)
        .bind(row.ended_ms)
        .bind(side_by_side)
        .bind(&row.verify)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// REV approved the integrated candidate: every unit is in that tree.
pub(crate) async fn approve(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    run: Uuid,
    tree: &str,
    round: usize,
) -> Result<()> {
    sqlx::query("UPDATE work_items SET approved_tree=$2,round=$3 WHERE run_id=$1")
        .bind(run)
        .bind(tree)
        .bind(round as i32)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
