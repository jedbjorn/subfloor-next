//! The flags each role gets without asking. A flag counts for one stream:
//! its feature's, or its own when it has none (`flag_streams`). DEV and
//! everyone else on a feature reads that feature's; PLN reads the whole
//! stream's, because the next spec there takes in what fits. Agents change
//! flags with their records tool (`records::write`), where only PLN closes.
//! The person closes and reopens them on the Flags page.
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

/// Lines of one list. The rest are counted, never dropped in silence.
const LINES: i64 = 20;

/// A feature's open flags in its chats' scope. That text decides whether a
/// session can resume, so it holds nothing that changes by itself.
pub(crate) async fn on_feature(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    feature: Uuid,
) -> sqlx::Result<String> {
    let rows = sqlx::query_as::<_, (String, i64)>(
        "SELECT 'Open flag: #'||n.number||' · '||t.title,count(*) OVER() FROM flags t
         JOIN flag_numbers n ON n.flag_id=t.id WHERE t.project_id=$1 AND t.feature_id=$2 AND NOT t.resolved
         ORDER BY n.number DESC LIMIT $3",
    )
    .bind(project)
    .bind(feature)
    .bind(LINES)
    .fetch_all(&mut **tx)
    .await?;
    Ok(list(rows, "Read the feature for"))
}

/// What PLN reads when it starts on a feature, wherever its chat goes on
/// without its session. A new chat has the same in `position::look`.
pub(crate) async fn for_planner(db: &PgPool, project: Uuid, feature: Uuid) -> sqlx::Result<String> {
    let (rows, total) = beside(db, project, feature).await?;
    let mut out = String::new();
    if !rows.is_empty() {
        out += &format!("\n{BESIDE}:\n");
        let rows = rows.into_iter().map(|row| (format!("- {row}"), total));
        out += &list(rows.collect(), "Read the stream for");
    }
    let unfiled = unfiled(db, project).await?;
    if unfiled > 0 {
        out += &format!("Open flags without a stream: {unfiled} (kind flag, status unfiled).\n");
    }
    Ok(out)
}

pub(crate) const BESIDE: &str = "Other open flags in this feature's stream";

/// The other open flags of a feature's stream, and how many there are.
pub(crate) async fn beside(
    db: &PgPool,
    project: Uuid,
    feature: Uuid,
) -> sqlx::Result<(Vec<String>, i64)> {
    let rows = sqlx::query_as::<_, (String, i64)>(
        "SELECT 'Flag #'||n.number||' · '||t.title||flag_marks(t)
                ||coalesce(' · Feature #'||fn.number||' · '||f.title,''),count(*) OVER()
         FROM flags t JOIN flag_numbers n ON n.flag_id=t.id JOIN flag_streams s ON s.flag_id=t.id
         LEFT JOIN features f ON f.id=t.feature_id LEFT JOIN feature_numbers fn ON fn.feature_id=f.id
         WHERE t.project_id=$1 AND NOT t.resolved AND t.feature_id IS DISTINCT FROM $2
           AND s.stream_id=(SELECT stream_id FROM features WHERE id=$2 AND project_id=$1)
         ORDER BY array_position(ARRAY['high','medium','low'],t.priority),n.number DESC LIMIT $3",
    )
    .bind(project)
    .bind(feature)
    .bind(LINES)
    .fetch_all(db)
    .await?;
    let total = rows.first().map_or(0, |r| r.1);
    Ok((rows.into_iter().map(|r| r.0).collect(), total))
}

/// How many open flags have no stream yet.
pub(crate) async fn unfiled(db: &PgPool, project: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM flags t JOIN flag_streams s ON s.flag_id=t.id
         WHERE t.project_id=$1 AND NOT t.resolved AND s.stream_id IS NULL",
    )
    .bind(project)
    .fetch_one(db)
    .await
}

/// The open flags of a feature that was just marked shipped.
pub(crate) async fn left_on(
    tx: &mut Transaction<'_, Postgres>,
    feature: Uuid,
    role: &str,
) -> sqlx::Result<String> {
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT '#'||n.number||' · '||t.title FROM flags t JOIN flag_numbers n ON n.flag_id=t.id
         WHERE t.feature_id=$1 AND NOT t.resolved ORDER BY n.number",
    )
    .bind(feature)
    .fetch_all(&mut **tx)
    .await?;
    if rows.is_empty() {
        return Ok(String::new());
    }
    let then = if role == "PLN" {
        "Look at each once: close what is done, move what belongs elsewhere, leave what is still real."
    } else {
        "PLN closes flags: report the ones that are fixed."
    };
    Ok(format!(
        " It still has open flags: {}. {then}",
        rows.join("; ")
    ))
}

fn list(rows: Vec<(String, i64)>, more: &str) -> String {
    let Some(total) = rows.first().map(|r| r.1) else {
        return String::new();
    };
    let left = total - rows.len() as i64;
    let mut out: String = rows.into_iter().map(|r| r.0 + "\n").collect();
    if left > 0 {
        out += &format!("{more} {left} more open flags.\n");
    }
    out
}
