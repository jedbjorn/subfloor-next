//! What members of a project see of each other: who made a decision or
//! changed a record last, and what each teammate's Builds and Sprints are on
//! now. A person's name, a shared record and a stage, never anything from
//! their conversations. Migration 0093 keeps the names; a project's sole
//! member sees none.
use crate::{App, auth::LOCAL};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// The server owner's name as other members read it.
pub(crate) fn owner(app: &App) -> String {
    let owner = app.access().owner;
    if owner == LOCAL {
        "Server owner".into()
    } else {
        owner
    }
}

pub(crate) fn name(app: &App, login: &str) -> String {
    if login == LOCAL {
        owner(app)
    } else {
        login.to_owned()
    }
}

/// Name whose change this transaction makes, and the role whose chat it
/// came from. Every planning record it writes keeps both.
pub(crate) async fn acting(
    tx: &mut Transaction<'_, Postgres>,
    login: &str,
    via: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(
        "SELECT set_config('subfloor.person',$1,true),set_config('subfloor.via',coalesce($2,''),true)",
    )
    .bind(login)
    .bind(via)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Every open Build and Sprint of the reader's teammates, newest first.
pub(crate) async fn work(app: &App, project: Uuid, login: &str) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(include_str!("team_work.sql"))
        .bind(project)
        .bind(login)
        .bind(owner(app))
        .fetch_all(&app.db)
        .await
}

#[derive(Deserialize)]
struct Feature {
    id: Uuid,
    number: i32,
    title: String,
}

#[derive(Deserialize)]
struct Work {
    by: String,
    kind: String,
    stage: String,
    feature: Option<Feature>,
    started_at: String,
}

fn stage(code: &str) -> &'static str {
    match code {
        "queued" => "queued",
        "planning" => "planning",
        "building" => "building",
        "review" => "in review",
        "waiting" => "waiting on them",
        "paused" => "paused",
        _ => "finishing",
    }
}

impl Work {
    fn line(&self) -> String {
        let kind = match self.kind.as_str() {
            "sprint" => "a Sprint",
            "mini-sprint" => "a Mini-sprint",
            _ => "a Quick fix",
        };
        let feature = self.feature.as_ref().map_or_else(String::new, |f| {
            let title = crate::labels::single_line(&f.title);
            format!(" for Feature #{} · {title}", f.number)
        });
        // "2026-12-22T14:02" reads the same with a space.
        let started = self.started_at.get(..16).unwrap_or_default();
        format!(
            "- {}: {kind}{feature}, {}, started {} UTC\n",
            self.by,
            stage(&self.stage),
            started.replace('T', " ")
        )
    }
}

/// Work named in one turn at most; the rest is counted.
const LINES: usize = 12;

fn lines(rows: Vec<Value>, feature: Option<Uuid>) -> String {
    let work: Vec<Work> = rows
        .into_iter()
        .filter_map(|row| serde_json::from_value(row).ok())
        .filter(|w: &Work| feature.is_none_or(|id| w.feature.as_ref().is_some_and(|f| f.id == id)))
        .collect();
    let mut out: String = work.iter().take(LINES).map(Work::line).collect();
    if work.len() > LINES {
        out.push_str(&format!("- and {} more\n", work.len() - LINES));
    }
    out
}

/// What teammates have in progress, one line each.
async fn work_now(app: &App, project: Uuid, login: &str) -> sqlx::Result<String> {
    Ok(lines(work(app, project, login).await?, None))
}

/// The same for the turns that plan: PLN's and ADM's.
pub(crate) async fn planning(app: &App, project: Uuid, login: &str) -> sqlx::Result<String> {
    let lines = work_now(app, project, login).await?;
    Ok(if lines.is_empty() {
        lines
    } else {
        format!("In progress by teammates. Plan around it instead of planning it again.\n{lines}")
    })
}

/// The same for one feature, where an agent looks it up.
pub(crate) async fn on_feature(
    app: &App,
    project: Uuid,
    login: &str,
    feature: Uuid,
) -> sqlx::Result<String> {
    let lines = lines(work(app, project, login).await?, Some(feature));
    Ok(if lines.is_empty() {
        lines
    } else {
        format!("In progress by teammates:\n{lines}")
    })
}

/// `alice` for alice@example.com, unless another listed name starts so too.
/// Decisions are read on every turn, so their names stay short.
pub(crate) fn short<'a>(name: &'a str, all: &[&str]) -> &'a str {
    let Some((lead, _)) = name.split_once('@') else {
        return name;
    };
    let shared = all
        .iter()
        .any(|other| *other != name && other.split('@').next() == Some(lead));
    if shared { name } else { lead }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_shorten_only_while_they_stay_apart() {
        let all = ["ana@example.com", "ben@example.com", "ana@example.org"];
        assert_eq!(short(all[0], &all), "ana@example.com");
        assert_eq!(short(all[1], &all), "ben");
        assert_eq!(short("Server owner", &all), "Server owner");
    }

    #[test]
    fn work_says_who_what_and_the_stage() {
        let id = Uuid::from_u128(7);
        let row = |feature: Value, stage: &str| {
            json!({"by":"ana@example.com","kind":"build","stage":stage,"feature":feature,
                "started_at":"2026-12-22T14:02:11.5+00:00"})
        };
        let linked = row(json!({"id":id,"number":4,"title":"Sign\nin"}), "review");
        let rows = vec![linked, row(Value::Null, "waiting")];
        assert_eq!(
            lines(rows.clone(), None),
            "- ana@example.com: a Quick fix for Feature #4 · Sign in, in review, started 2026-12-22 14:02 UTC\n\
             - ana@example.com: a Quick fix, waiting on them, started 2026-12-22 14:02 UTC\n"
        );
        assert_eq!(lines(rows, Some(id)).lines().count(), 1);
        let many = vec![row(Value::Null, "building"); 15];
        assert!(lines(many, None).ends_with("- and 3 more\n"));
    }
}
