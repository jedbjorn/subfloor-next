//! `project_records` with kind benchmark: the current results, found the way
//! grep finds them. Whatever else is sent, the answer is never an error.
use super::{
    Grant, UNAVAILABLE, number,
    read::{HEAD, member, page, whole},
};
use serde_json::Value;

const DATED: &str = "SELECT b.number,b.name,b.body,
        to_char(b.measured_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') AS measured,
        coalesce(' · Feature #'||f.number,'')||coalesce(' · Spec #'||s.number,'')
            ||coalesce(' · commit '||b.commit_id,'')||' · '||b.role AS source
    FROM benchmark_current b
    LEFT JOIN feature_numbers f ON f.feature_id=b.feature_id
    LEFT JOIN document_numbers s ON s.document_id=b.spec_id
    WHERE b.project_id=$1 ";

#[derive(sqlx::FromRow)]
struct Current {
    number: i32,
    name: String,
    body: String,
    measured: String,
    source: String,
}

impl Current {
    /// What names it, and its text as written.
    fn shown(&self) -> String {
        format!(
            "Benchmark #{} · {} · {}{}\n{}\n",
            self.number,
            self.name,
            self.measured,
            self.source,
            self.body.trim_end()
        )
    }
}

pub(super) fn is(args: &Value) -> bool {
    matches!(args["kind"].as_str(), Some("benchmark" | "benchmarks"))
}

pub(super) async fn run(g: &Grant, args: &Value) -> Result<String, String> {
    member(g).await?;
    let item = number(args.get("number")).ok().flatten();
    let words: Vec<String> = args["query"]
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .map(|w| w.to_lowercase().replace('\0', ""))
        .take(8)
        .collect();
    let text = answer(g, item, &words).await.map_err(|e| {
        eprintln!("Benchmark lookup failed: {e}");
        UNAVAILABLE.to_owned()
    })?;
    // A page the answer does not have is its first.
    whole(&text, page(args.get("page")).unwrap_or(1))
        .or_else(|_| whole(&text, 1))
        .ok()
        .flatten()
        .map(|text| format!("{HEAD}{text}"))
        .ok_or_else(|| UNAVAILABLE.to_owned())
}

async fn answer(g: &Grant, item: Option<i32>, words: &[String]) -> sqlx::Result<String> {
    if let Some(item) = item
        && let Some(found) = one(g, item).await?
    {
        return Ok(found);
    }
    if !words.is_empty() {
        let found = sqlx::query_as::<_, Current>(&format!(
            "{DATED} AND NOT EXISTS(SELECT FROM unnest($2::text[]) w
                WHERE strpos(lower(b.name||' '||b.body),w)=0)
             ORDER BY b.measured_at DESC,b.number"
        ))
        .bind(g.project)
        .bind(words)
        .fetch_all(&g.app.db)
        .await?;
        if !found.is_empty() {
            let mut out = format!(
                "Current results that match, newest first ({}):\n",
                found.len()
            );
            for result in found {
                out += &format!("\n{}", result.shown());
            }
            return Ok(out);
        }
    }
    let all =
        sqlx::query_as::<_, Current>(&format!("{DATED} ORDER BY b.measured_at DESC,b.number"))
            .bind(g.project)
            .fetch_all(&g.app.db)
            .await?;
    if all.is_empty() {
        return Ok("This project has no benchmarks yet.".to_owned());
    }
    let mut out = if item.is_some() || !words.is_empty() {
        "Nothing matches. ".to_owned()
    } else {
        String::new()
    };
    out += &format!(
        "All current benchmarks ({}), newest first; read one by number or search with query:\n",
        all.len()
    );
    for result in all {
        out += &format!(
            "- #{} · {} · {} — {}\n",
            result.number,
            result.name,
            result.measured,
            headings(&result.body)
        );
    }
    Ok(out)
}

/// One benchmark in full, with the runs its work still holds.
async fn one(g: &Grant, item: i32) -> sqlx::Result<Option<String>> {
    let Some(current) = sqlx::query_as::<_, Current>(&format!("{DATED} AND b.number=$2"))
        .bind(g.project)
        .bind(item)
        .fetch_optional(&g.app.db)
        .await?
    else {
        return Ok(None);
    };
    let mut out = current.shown();
    let earlier = sqlx::query_as::<_, (String, String)>(
        "SELECT to_char(r.measured_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI')
                ||coalesce(' · Feature #'||f.number,'')||coalesce(' · commit '||r.commit_id,''),
            r.body
         FROM benchmarks b JOIN benchmark_runs r ON r.benchmark_id=b.id
         LEFT JOIN feature_numbers f ON f.feature_id=r.feature_id
         WHERE b.project_id=$1 AND b.number=$2
         ORDER BY r.measured_at DESC,r.seq DESC OFFSET 1",
    )
    .bind(g.project)
    .bind(item)
    .fetch_all(&g.app.db)
    .await?;
    if !earlier.is_empty() {
        out += &format!("\nEarlier runs ({}), newest first:\n", earlier.len());
        for (run, body) in earlier {
            out += &format!("\n{run}\n{}\n", body.trim_end());
        }
    }
    Ok(Some(out))
}

/// What a result is about, in a line.
fn headings(body: &str) -> String {
    let all = body
        .lines()
        .filter(|line| line.starts_with('#'))
        .map(|line| line.trim_start_matches('#').trim())
        .collect::<Vec<_>>()
        .join(" / ");
    all[..all.floor_char_boundary(160)].to_owned()
}

/// The benchmark a person told an agent to remove.
pub(super) async fn remove(g: &Grant, item: Option<i32>) -> Result<String, String> {
    let item = item.ok_or("Send the benchmark's number.")?;
    match crate::benchmarks::remove(&g.app.db, g.project, Some(item), None).await {
        Ok(Some(name)) => Ok(format!(
            "Removed benchmark #{item}, {name}, with all its runs."
        )),
        Ok(None) => Err(format!("No benchmark #{item} in this project.")),
        Err(e) => {
            eprintln!("Benchmark removal failed: {e}");
            Err(UNAVAILABLE.to_owned())
        }
    }
}
