//! What a new chat is shown of the project: the records its note names and
//! the live facts, one line each, read when the chat starts. Every line has
//! the kind and number that `project_records` opens.
use super::{Opening, pointers};
use crate::records::{self, Brief};
use std::collections::HashSet;

/// Lines of one list; the rest is counted.
const RUNNING: i64 = 6;
const FINISHED: i64 = 3;
const QUESTIONS: i64 = 6;
const FLAGS: i64 = 5;
const FEATURES: i64 = 5;
/// Read beyond that, for the ones the chat was told already.
const SPARE: i64 = 20;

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

/// The record a line is about, such as "Flag #3". Titles never decide.
fn subject(line: &str) -> Option<String> {
    let line = line.strip_prefix("- ").unwrap_or(line);
    // As a feature's scope names its own flags (`flags::on_feature`).
    let line = line.replacen("Open flag: #", "Flag #", 1);
    let name = line.split(" · ").next()?;
    let (_, number) = name.rsplit_once('#')?;
    number.parse::<i32>().ok().map(|_| name.to_owned())
}

/// Lists of records in which each record is told once.
struct Told {
    out: String,
    told: HashSet<String>,
}

impl Told {
    fn new(before: &[&str]) -> Self {
        let lines = before.iter().flat_map(|text| text.lines());
        Self {
            out: String::new(),
            told: lines.filter_map(subject).collect(),
        }
    }

    /// The first `limit` rows that were not told yet.
    fn list(&mut self, mut list: Brief, limit: i64) {
        let all = list.rows.len();
        list.rows
            .retain(|row| subject(row).is_none_or(|name| !self.told.contains(&name)));
        let dropped = all - list.rows.len();
        list.total -= dropped as i64;
        list.rows.truncate(limit as usize);
        self.told
            .extend(list.rows.iter().filter_map(|row| subject(row)));
        if dropped > 0 {
            list.heading += ", besides those above";
        }
        self.out += &list.text();
    }
}

/// What is going on in the project for this person. `before` is what the new
/// chat was already told here.
pub(super) async fn facts(
    grant: &records::Grant,
    new: &Opening<'_>,
    before: &str,
) -> sqlx::Result<String> {
    let (app, project, _) = grant.reader();
    let mut facts = Told::new(&[before, new.scope]);
    let brief = |heading: &str, (rows, total): (Vec<String>, i64)| Brief {
        heading: heading.into(),
        rows,
        total,
    };
    // What it was told of its feature leaves out where that stands.
    let on = (new.scope.lines().filter_map(subject)).find(|name| name.starts_with("Feature #"));
    if let Some(on) = on.filter(|on| !Told::new(&[before]).told.contains(on))
        && let Some((_, number)) = on.rsplit_once('#')
        && let Ok(number) = number.parse()
    {
        let rows = records::numbered(grant, "feature", &[number]).await?;
        facts.out += &brief("This chat's feature", (rows, 1)).text();
    }
    if let Some(starter) = new.starter {
        for list in starter.records(grant, new.feature).await? {
            facts.list(list, i64::MAX);
        }
    }
    // This turn's own work is no news to it.
    facts.told.extend(new.own.and_then(subject));
    for (heading, status, limit) in [
        ("Work under way", "running", RUNNING),
        ("Last finished", "finished", FINISHED),
    ] {
        let found = records::lines(grant, "work", status, limit + SPARE).await?;
        let mut list = brief(heading, found);
        if status == "finished" {
            // How much ever finished says nothing.
            list.total = 0;
        }
        facts.list(list, limit);
    }
    let found = questions(grant, new).await?;
    facts.list(
        brief("Other roles and stopped work wait for the person", found),
        QUESTIONS,
    );
    let mut unfiled = 0;
    if let Some(feature) = new.feature.filter(|_| new.plans) {
        let found = crate::flags::beside(&app.db, project, feature).await?;
        facts.list(brief(crate::flags::BESIDE, found), i64::MAX);
        unfiled = crate::flags::unfiled(&app.db, project).await?;
    }
    let (found, open) = flags(grant).await?;
    facts.list(
        brief("Flags that wait for the person or are high priority", found),
        FLAGS,
    );
    if open > 0 {
        facts.out += &format!("Open flags in all: {open}");
        if unfiled > 0 {
            facts.out += &format!(" ({unfiled} without a stream: kind flag, status unfiled)");
        }
        facts.out += ".\n";
    }
    let found = records::lines(grant, "feature", "in_progress", FEATURES + SPARE).await?;
    facts.list(brief("Features in progress", found), FEATURES);
    let rest: Vec<&str> = (new.open_features.iter())
        .map(String::as_str)
        .filter(|name| {
            let number = name.split(' ').next().unwrap_or_default();
            !facts.told.contains(&format!("Feature {number}"))
        })
        .collect();
    if !rest.is_empty() {
        facts.out += &format!("Other open features: {}.\n", rest.join("; "));
    }
    Ok(facts.out)
}

/// What else the person still owes an answer, newest first: the questions of
/// other roles, and work that stopped for them. This role's own questions
/// come with every message (`questions::reminder`).
async fn questions(grant: &records::Grant, new: &Opening<'_>) -> sqlx::Result<(Vec<String>, i64)> {
    let (app, project, login) = grant.reader();
    let rows = sqlx::query_as::<_, (String, String, i64)>(
        "SELECT who||' in '||coalesce(work_line(l),'chat \"'||left(o.title,80)||'\"'),left(o.body,360),count(*) OVER()
         FROM (
            SELECT 'Q'||q.number||' from '||q.role AS who,coalesce(c.title,'a deleted chat') AS title,q.run_id,q.body,q.created_at AS at,q.id
            FROM waiting_questions q LEFT JOIN conversations c ON c.id=q.conversation_id
            WHERE q.owner_login=$1 AND q.project_id=$2 AND q.role<>$3
            UNION ALL
            SELECT i.role,i.title,i.id,coalesce(h.question,i.question),i.updated_at,i.id
            FROM check_in i LEFT JOIN pending_questions h ON h.run_id=i.id
            WHERE i.owner_login=$1 AND i.project_id=$2 AND i.conversation_id<>$4
              AND coalesce(h.question,i.question) IS NOT NULL
         ) o LEFT JOIN work_labels l ON l.run_id=o.run_id AND l.number IS NOT NULL
         ORDER BY at DESC,o.who,o.id LIMIT $5",
    )
    .bind(login)
    .bind(project)
    .bind(new.role)
    .bind(new.conversation)
    .bind(QUESTIONS)
    .fetch_all(&app.db)
    .await?;
    let total = rows.first().map_or(0, |row| row.2);
    let line = crate::labels::single_line;
    let rows = rows.into_iter();
    Ok((
        rows.map(|(who, body, _)| format!("{}: {}", line(&who), line(&body)))
            .collect(),
        total,
    ))
}

/// The flags that matter without being asked for, how many there are, and
/// how many flags are open in all.
async fn flags(grant: &records::Grant) -> sqlx::Result<((Vec<String>, i64), i64)> {
    let (app, project, _) = grant.reader();
    let open = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM flags WHERE project_id=$1 AND NOT resolved",
    )
    .bind(project)
    .fetch_one(&app.db)
    .await?;
    let rows = sqlx::query_as::<_, (String, i64)>(
        "SELECT 'Flag #'||n.number||' · '||g.title||flag_marks(g)||coalesce(' · Feature #'||fn.number||' · '||f.title,''),
            count(*) OVER()
         FROM flags g JOIN flag_numbers n ON n.flag_id=g.id
         LEFT JOIN features f ON f.id=g.feature_id AND f.project_id=g.project_id
         LEFT JOIN feature_numbers fn ON fn.feature_id=f.id
         WHERE g.project_id=$1 AND NOT g.resolved AND (g.priority='high' OR g.next_up='you')
         ORDER BY array_position(ARRAY['high','medium','low'],g.priority),g.updated_at DESC,n.number LIMIT $2",
    )
    .bind(project)
    .bind(FLAGS + SPARE)
    .fetch_all(&app.db)
    .await?;
    let total = rows.first().map_or(0, |row| row.1);
    Ok(((rows.into_iter().map(|row| row.0).collect(), total), open))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(rows: &[&str], total: i64) -> Brief {
        Brief {
            heading: "Flags".into(),
            rows: rows.iter().map(|row| (*row).to_owned()).collect(),
            total,
        }
    }

    #[test]
    fn a_record_is_told_once() {
        let mut told = Told::new(&[
            "What those records are now:\n- Feature #4 · Rounding · next · Stream #1 · Billing\n",
            "Feature #9 · Totals\nOpen flag: #2 · Cents get lost\nAbout Flag #7 and Flag #8 · both\n",
        ]);
        told.list(
            list(&["Flag #2 · Cents", "Flag #7 · Slow", "Flag #5 · Late"], 9),
            1,
        );
        assert_eq!(
            told.out,
            "Flags, besides those above (1 of 8):\n- Flag #7 · Slow\n"
        );
        // What was cut off was not told.
        told.out.clear();
        told.list(list(&["Flag #7 · Slow", "Flag #5 · Late"], 2), 5);
        assert_eq!(told.out, "Flags, besides those above:\n- Flag #5 · Late\n");
        told.out.clear();
        told.list(list(&["Flag #7 · Slow"], 1), 5);
        assert_eq!(told.out, "");
        // A question names its chat, not a record it is about.
        told.list(
            list(
                &[
                    "PLN in chat \"Totals\": Which?",
                    "PLN in chat \"Totals\": Which?",
                ],
                2,
            ),
            5,
        );
        assert_eq!(told.out.lines().count(), 3);
        assert!(told.told.contains("Feature #4") && !told.told.contains("Stream #1"));
    }
}
