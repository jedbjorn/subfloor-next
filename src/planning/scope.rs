//! Linked specs and decisions of any size. What fits goes into the prompt;
//! the rest is named there. Reviewed work keeps the named ones as they were
//! at launch and gives them to its read-only roles as files.
use uuid::Uuid;

/// The line that stands in for a record the prompt does not show.
pub(crate) fn pointer(kind: &str, number: i32, title: &str) -> String {
    let record = if kind == "spec" { "document" } else { kind };
    format!(
        "Linked {kind} not shown here: #{number} · {title}. Read it before relying on this scope: scope/{kind}-{number}.md where that file exists, else project_records with kind {record}, number {number}.\n"
    )
}

/// Keep what the prompts of reviewed work name but do not show.
pub(crate) async fn save(
    tx: &mut super::Tx<'_>,
    project: Uuid,
    feature: Uuid,
    run: Uuid,
    shown: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO run_scope(run_id,file,body)
         SELECT $3,s.file,s.body FROM (
            SELECT 'spec-'||n.number||'.md' AS file,d.title||' (revision '||d.revision||')'||E'\\n\\n'||d.body AS body
            FROM documents d JOIN document_numbers n ON n.document_id=d.id
            WHERE d.project_id=$1 AND d.feature_id=$2 AND d.kind='spec' AND NOT d.retired AND NOT d.frozen
            UNION ALL
            SELECT 'decision-'||n.number||'.md',CASE WHEN d.later THEN $5||E'\\n\\n' ELSE '' END||d.body
            FROM feature_decisions f JOIN decisions d ON d.id=f.decision_id
            JOIN decision_numbers n ON n.decision_id=d.id
            WHERE d.project_id=$1 AND f.feature_id=$2 AND d.status='active'
         ) s WHERE strpos($4,'scope/'||s.file||' ')>0",
    )
    .bind(project)
    .bind(feature)
    .bind(run)
    .bind(shown)
    .bind(crate::jobs::LATER)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn files(db: &sqlx::PgPool, run: Uuid) -> sqlx::Result<Vec<(String, String)>> {
    sqlx::query_as("SELECT file,body FROM run_scope WHERE run_id=$1 ORDER BY file")
        .bind(run)
        .fetch_all(db)
        .await
}
