//! Linked specs and decisions of any size. What fits goes into the prompt;
//! the rest is named there. Keep the launch receipt, but give read-only
//! roles the original specs and current decisions as files.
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

/// Specs stay at launch. Only give the next role files for decisions still
/// named in its prompt, including any newly linked since launch.
pub(crate) async fn files(
    db: &mut sqlx::PgConnection,
    run: Uuid,
    decisions: &str,
) -> sqlx::Result<Vec<(String, String)>> {
    sqlx::query_as(
        "SELECT file,body FROM run_scope WHERE run_id=$1 AND file LIKE 'spec-%'
         UNION ALL
         SELECT 'decision-'||n.number||'.md',CASE WHEN d.later THEN $3||E'\n\n' ELSE '' END||d.body
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN feature_decisions f ON f.feature_id=r.feature_id
         JOIN decisions d ON d.id=f.decision_id AND d.project_id=c.project_id
         JOIN decision_numbers n ON n.decision_id=d.id
         WHERE r.id=$1 AND d.status='active' AND strpos($2,'scope/decision-'||n.number||'.md ')>0
         ORDER BY file",
    )
    .bind(run)
    .bind(decisions)
    .bind(crate::jobs::LATER)
    .fetch_all(db)
    .await
}
