//! The person's own sprints, mini-sprints and quick fixes, by the number the
//! app shows them under: the way into work under way and work just finished
//! from another chat. Only the person whose work it is reads it; a teammate's
//! shows as a stage and no more (`crate::teammates`).
use super::{
    Grant,
    read::{Found, whole},
};
use sqlx::types::Json;

/// Work still going on: queued, running, or stopped and waiting with nothing
/// after it in its chat.
macro_rules! open_work {
    () => {
        "(r.status IN ('queued','running') OR r.status='blocked' AND NOT r.cancel_requested
            AND NOT EXISTS(SELECT FROM runs newer WHERE newer.conversation_id=r.conversation_id
                AND (newer.created_at,newer.id)>(r.created_at,r.id)))"
    };
}

macro_rules! state {
    () => {
        "CASE WHEN r.question IS NOT NULL AND NOT r.question_set_aside THEN 'waits for the person'
            WHEN r.status='blocked' AND (r.resume_at IS NOT NULL OR r.limited->>'choice'='close') THEN 'paused at a usage limit'
            WHEN r.status IN ('queued','running') THEN r.status
            ELSE CASE r.status WHEN 'verified' THEN 'finished, checks passed' WHEN 'complete' THEN 'finished'
                    WHEN 'blocked' THEN 'stopped' ELSE r.status END
                ||coalesce(' '||to_char(r.finished_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI')||' UTC','') END"
    };
}

/// One line per piece of work, for `read::LISTS`. A sprint's units show with
/// their number only.
pub(super) const LIST: (&str, &str, &str) = (
    "work",
    "Work",
    concat!(
        "SELECT work_line(l)||' · '||",
        state!(),
        "||coalesce(' · Feature #'||fn.number||' · '||f.title,''),count(*) OVER()
         FROM work_labels l JOIN runs r ON r.id=l.run_id
         LEFT JOIN features f ON f.id=r.feature_id AND f.project_id=l.project_id
         LEFT JOIN feature_numbers fn ON fn.feature_id=f.id
         WHERE l.project_id=$1 AND l.owner_login=$5 AND l.number IS NOT NULL
            AND ($7::int[] IS NULL AND l.unit IS NULL OR l.number=ANY($7))
            AND ($3::text IS NULL OR ($3='running')=",
        open_work!(),
        ") AND NOT EXISTS(SELECT FROM unnest($2::text[]) w WHERE strpos(lower(l.label||' '||l.title),w)=0)
         ORDER BY l.number DESC,l.unit NULLS FIRST LIMIT $4"
    ),
);

#[derive(sqlx::FromRow)]
struct Work {
    line: String,
    feature: Option<String>,
    progress: String,
    question: Option<String>,
    /// What was asked for.
    prompt: String,
    summary: Option<String>,
    answer: String,
    verification: String,
    diff: String,
    units: Json<Vec<String>>,
    records: Json<Vec<String>>,
}

pub(super) async fn read(g: &Grant, n: i32, page: usize) -> Found {
    let work = sqlx::query_as::<_, Work>(concat!(
        "SELECT work_line(l)||' · '||",
        state!(),
        " AS line,'Feature #'||fn.number||' · '||f.title||' · '||f.status AS feature,
            CASE WHEN ",
        open_work!(),
        " THEN r.progress ELSE '' END AS progress,
            CASE WHEN NOT r.question_set_aside THEN r.question END AS question,
            r.prompt,r.delivery#>>'{conclusion,summary}' AS summary,r.answer,r.verification,r.diff,
            coalesce((SELECT jsonb_agg('Unit '||w.unit||' · '||w.title||' · '||w.state
                    ||coalesce(' · '||w.summary,'') ORDER BY w.position)
                FROM work_items w WHERE w.run_id=r.id),'[]') AS units,
            coalesce((SELECT jsonb_agg(CASE d.kind WHEN 'spec' THEN 'Spec #' ELSE 'Doc #' END||dn.number||' · '||d.title)
                FROM delivery_documents dd JOIN documents d ON d.id IN (dd.spec_id,dd.doc_id) AND d.project_id=$1
                JOIN document_numbers dn ON dn.document_id=d.id WHERE dd.run_id=r.id),'[]') AS records
         FROM work_labels l JOIN runs r ON r.id=l.run_id
         LEFT JOIN features f ON f.id=r.feature_id AND f.project_id=l.project_id
         LEFT JOIN feature_numbers fn ON fn.feature_id=f.id
         WHERE l.project_id=$1 AND l.owner_login=$2 AND l.number=$3 AND l.unit IS NULL"
    ))
    .bind(g.project)
    .bind(&g.login)
    .bind(n)
    .fetch_optional(&g.app.db)
    .await?;
    work.map_or(Ok(None), |work| whole(&work.text(), page))
}

impl Work {
    fn text(&self) -> String {
        let mut out = format!("{}\n", self.line);
        let mut add = |heading: &str, body: &str| {
            let body = body.trim();
            if !body.is_empty() {
                out += &format!("\n{heading}:\n{body}\n");
            }
        };
        add("For", self.feature.as_deref().unwrap_or_default());
        add("Now", &self.progress);
        add(
            "Question to the person",
            self.question.as_deref().unwrap_or_default(),
        );
        add("Units", &self.units.join("\n"));
        add("Records it left", &self.records.join("\n"));
        add("Asked", &self.prompt);
        // A delivery's own summary says it for the whole of it.
        add(
            "Its agent's report",
            self.summary.as_deref().unwrap_or(&self.answer),
        );
        add("Checks", tail(&self.verification));
        add("Its patch", &self.diff);
        out
    }
}

/// The end of a check log says how it went.
fn tail(log: &str) -> &str {
    const END: usize = 1500;
    &log[log.ceil_char_boundary(log.len().saturating_sub(END))..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_shows_what_it_has() {
        let mut work = Work {
            line: "Quick fix #3 · Round totals · finished".into(),
            feature: None,
            progress: String::new(),
            question: None,
            prompt: "Round totals".into(),
            summary: None,
            answer: "Rounded.".into(),
            verification: format!("{}done", "é".repeat(2000)),
            diff: String::new(),
            units: Json(Vec::new()),
            records: Json(Vec::new()),
        };
        let text = work.text();
        assert!(
            text.starts_with("Quick fix #3 · Round totals · finished\n\nAsked:\nRound totals\n")
        );
        assert!(text.contains("Its agent's report:\nRounded.\n") && text.ends_with("édone\n"));
        assert!(!text.contains("Now:") && !text.contains("Its patch"));
        work.summary = Some("All of it.".into());
        assert!(work.text().contains("report:\nAll of it.\n") && !work.text().contains("Rounded."));
    }
}
