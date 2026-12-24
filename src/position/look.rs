//! What a new chat is shown of the project: the records its note names and
//! the live facts, one line each, read when the chat starts. Every line has
//! the kind and number that `project_records` opens.
use super::pointers;
use crate::records;
use uuid::Uuid;

/// Lines of one list; the rest is counted.
const RUNNING: i64 = 6;
const FINISHED: i64 = 3;
const QUESTIONS: i64 = 6;
const FLAGS: i64 = 5;
const FEATURES: i64 = 5;

/// What the note's records are now.
pub(super) async fn pointed(grant: &records::Grant, note: &str) -> sqlx::Result<String> {
    let pointers = pointers(note);
    let mut out = String::new();
    let mut done: Vec<&str> = Vec::new();
    for kind in pointers.iter().map(|p| p.kind) {
        if done.contains(&kind) {
            continue;
        }
        done.push(kind);
        let numbers: Vec<i32> = (pointers.iter())
            .filter(|p| p.kind == kind)
            .map(|p| p.number)
            .collect();
        for line in records::numbered(grant, kind, &numbers).await? {
            out += &format!("- {line}\n");
        }
    }
    Ok(out)
}

/// What is going on in the project for this person. `own` is the work of the
/// turn that reads it.
pub(super) async fn facts(
    grant: &records::Grant,
    chat: Uuid,
    own: Option<&str>,
) -> sqlx::Result<String> {
    let mut out = String::new();
    for (heading, status, limit) in [
        ("Work under way", "running", RUNNING),
        ("Last finished", "finished", FINISHED),
    ] {
        // One more, in case this turn's own work is among them.
        let (mut rows, mut total) = records::lines(grant, "work", status, limit + 1).await?;
        let all = rows.len();
        rows.retain(|row| own.is_none_or(|own| !row.starts_with(own)));
        total -= (all - rows.len()) as i64;
        rows.truncate(limit as usize);
        let counted = status == "running";
        list(&mut out, heading, &rows, total.max(0), counted);
    }
    let (rows, total) = questions(grant, chat).await?;
    list(
        &mut out,
        "Questions still open for the person",
        &rows,
        total,
        true,
    );
    let (rows, total, open) = flags(grant).await?;
    list(&mut out, "Open high-priority flags", &rows, total, true);
    if open > total {
        out += &format!("{open} flags are open in all.\n");
    }
    let (rows, total) = records::lines(grant, "feature", "in_progress", FEATURES).await?;
    list(&mut out, "Features in progress", &rows, total, true);
    Ok(out)
}

fn list(out: &mut String, heading: &str, rows: &[String], total: i64, counted: bool) {
    if rows.is_empty() {
        return;
    }
    *out += heading;
    if counted && total > rows.len() as i64 {
        *out += &format!(" ({} of {total})", rows.len());
    }
    *out += ":\n";
    for row in rows {
        *out += &format!("- {row}\n");
    }
}

/// The one place that reads the person's open questions for a new chat: what
/// each of their other chats still waits for, newest first.
async fn questions(grant: &records::Grant, chat: Uuid) -> sqlx::Result<(Vec<String>, i64)> {
    let (app, project, login) = grant.reader();
    let rows = sqlx::query_as::<_, (String, String, String, i64)>(
        "SELECT i.role,coalesce(work_line(l),'chat \"'||left(i.title,80)||'\"'),
            left(coalesce(q.question,i.question),360),count(*) OVER()
         FROM check_in i LEFT JOIN pending_questions q ON q.run_id=i.id
         LEFT JOIN work_labels l ON l.run_id=i.id AND l.number IS NOT NULL
         WHERE i.owner_login=$1 AND i.project_id=$2 AND i.conversation_id<>$3
           AND coalesce(q.question,i.question) IS NOT NULL
         ORDER BY i.updated_at DESC,i.id LIMIT $4",
    )
    .bind(login)
    .bind(project)
    .bind(chat)
    .bind(QUESTIONS)
    .fetch_all(&app.db)
    .await?;
    let total = rows.first().map_or(0, |row| row.3);
    let line = crate::labels::single_line;
    let rows = rows.into_iter();
    Ok((
        rows.map(|(role, from, question, _)| {
            format!("{role} in {}: {}", line(&from), line(&question))
        })
        .collect(),
        total,
    ))
}

/// The flags that matter without being asked for, how many there are, and
/// how many flags are open in all.
async fn flags(grant: &records::Grant) -> sqlx::Result<(Vec<String>, i64, i64)> {
    let (app, project, _) = grant.reader();
    let open = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM flags WHERE project_id=$1 AND NOT resolved",
    )
    .bind(project)
    .fetch_one(&app.db)
    .await?;
    let rows = sqlx::query_as::<_, (String, i64)>(
        "SELECT 'Flag #'||n.number||' · '||g.title||coalesce(' · Feature #'||fn.number||' · '||f.title,''),
            count(*) OVER()
         FROM flags g JOIN flag_numbers n ON n.flag_id=g.id
         LEFT JOIN features f ON f.id=g.feature_id AND f.project_id=g.project_id
         LEFT JOIN feature_numbers fn ON fn.feature_id=f.id
         WHERE g.project_id=$1 AND NOT g.resolved AND g.priority='high'
         ORDER BY g.updated_at DESC,n.number LIMIT $2",
    )
    .bind(project)
    .bind(FLAGS)
    .fetch_all(&app.db)
    .await?;
    let total = rows.first().map_or(0, |row| row.1);
    Ok((rows.into_iter().map(|row| row.0).collect(), total, open))
}
