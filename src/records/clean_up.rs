//! A clean-up of a person's decisions with the planner, as its skill
//! (`decisions-maintenance`) uses it: the list with what the person said, and
//! the one write. The list is the one work is given (`decisions::given`); the
//! write is the person's own edits (`decisions::store`).
use super::{
    Grant,
    read::{Found, Missing, whole},
};
use crate::decisions::{
    self,
    given::{self, Given},
    jev::clip,
    store::{Act, Change, CleanUp, Entry, Source},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

/// Of what the person said behind an entry: the newest messages, and the
/// bytes of each. All of it comes with the decision's number.
const MESSAGES: usize = 2;
const SAID: usize = 500;

const PLANNER: &str = "PLN cleans up decisions, in a chat with the person.";
const PRIVATE: &str = "What they said is theirs alone: never publish it.";

/// Every decision of the list as it stands, for a clean-up: the person's own
/// in one stream, or those for the whole project.
pub(super) async fn list(g: &Grant, stream: Option<i32>, page: usize) -> Found {
    if !g.plans_in_chat() {
        return Err(Missing::Page(PLANNER.into()));
    }
    let db = &g.app.db;
    let mut con = db.acquire().await?;
    let (id, name, all): (Option<Uuid>, String, Given) = match stream {
        None => {
            let all = given::read(&mut con, &g.login, g.project, None, "").await?;
            (None, "the whole project".into(), all)
        }
        Some(number) => {
            let found: Option<(Uuid, String)> = sqlx::query_as(
                "SELECT s.id,s.name FROM streams s JOIN stream_numbers n ON n.stream_id=s.id
                 WHERE s.project_id=$1 AND n.number=$2",
            )
            .bind(g.project)
            .bind(number)
            .fetch_optional(&mut *con)
            .await?;
            let Some((id, name)) = found else {
                return Ok(None);
            };
            let named = format!("Stream #{number}");
            let all = given::of_stream(&mut con, &g.login, g.project, id, &named).await?;
            (Some(id), format!("{named} · {name}"), all)
        }
    };
    let own = all.own();
    #[derive(sqlx::FromRow)]
    struct Row {
        #[sqlx(flatten)]
        entry: Entry,
        said_on: String,
    }
    let ids: Vec<Uuid> = own.iter().map(|(id, _)| *id).collect();
    let entries: HashMap<Uuid, Row> = sqlx::query_as::<_, Row>(
        "SELECT e.*,to_char(entry_said(e.id) AT TIME ZONE 'UTC','YYYY-MM-DD') AS said_on
         FROM entries e WHERE e.id=ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *con)
    .await?
    .into_iter()
    .map(|row| (row.entry.id, row))
    .collect();
    drop(con);
    let mut sources: Vec<Source> = Vec::new();
    for source in entries.values().flat_map(|row| &row.entry.sources) {
        if !sources.contains(source) {
            sources.push(source.clone());
        }
    }
    let said: HashMap<(Uuid, String), String> = decisions::evidence(db, &g.login, &sources)
        .await?
        .into_iter()
        .map(|(source, text)| ((source.run, source.message), text))
        .collect();

    let (mut lines, mut inherited) = (Vec::new(), Vec::new());
    for (entry, line) in &own {
        let Some(Row { entry: e, said_on }) = entries.get(entry) else {
            continue;
        };
        // What was decided for a stream this one was split from is not its own.
        if e.stream_id != id {
            inherited.push(line.clone());
            continue;
        }
        let state = match e.distil.as_deref() {
            Some("waits") => " · a long record that waits for its pass",
            Some(_) => " · a long record, left as it is",
            None => "",
        };
        let by = if e.by_hand { "by hand" } else { "by the engine" };
        let mut text = format!("{line}{state}\n  revision {} · {said_on} · written {by}", e.revision);
        let quotes = e.sources.iter().rev().filter_map(|s| said.get(&(s.run, s.message.clone())));
        for quote in quotes.take(MESSAGES) {
            let quote = quote.split_whitespace().collect::<Vec<_>>().join(" ");
            text += &format!("\n  they said: “{}”", clip(&quote, SAID));
        }
        lines.push(text);
    }
    let mut out = format!(
        "Your person's decisions, {name} ({}), the newest first. {PRIVATE}\n",
        lines.len()
    );
    let (_, related, all_related) = all.short();
    let related_heading = format!("Related, from other streams, for context only ({all_related}):");
    for (heading, lines) in [
        ("", lines),
        ("From the stream it was split from, for context only:", inherited),
        (&related_heading, if id.is_some() { related } else { Vec::new() }),
    ] {
        if !lines.is_empty() && !heading.is_empty() {
            out += &format!("\n{heading}\n");
        }
        for line in lines {
            out += &format!("- {line}\n");
        }
    }
    whole(&out, page)
}

/// Everything the planner's person said behind one decision of theirs.
pub(super) async fn said(g: &Grant, decision: Uuid) -> sqlx::Result<String> {
    if !g.plans_in_chat() {
        return Ok(String::new());
    }
    let db = &g.app.db;
    let Some(e) = decisions::store::entry(db, decision).await?.filter(|e| e.owner == g.login) else {
        return Ok(String::new());
    };
    let mut out = String::new();
    for (_, text) in decisions::evidence(db, &g.login, &e.sources).await? {
        out += &format!("\n- “{}”", text.trim());
    }
    if !out.is_empty() {
        out.insert_str(0, &format!("\n\nWhat your person said about it. {PRIVATE}"));
    }
    Ok(out)
}

// The write.

const SHAPE: &str = "Send changes as the skill decisions-maintenance says: each with change (reword, combine, retire, preference, move or lift_mark), entries as number and revision, and body, stream or global where it takes one.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sent {
    change: Act,
    entries: Vec<Named>,
    body: Option<String>,
    stream: Option<i32>,
    #[serde(default)]
    global: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    number: i32,
    revision: i32,
}

/// The changes, as the tool describes them.
pub(super) fn schema() -> Value {
    json!({"type":"array","description":"With clean_up_decisions.","items":{"type":"object","properties":{
        "change":{"type":"string","enum":["reword","combine","retire","preference","move","lift_mark"]},
        "entries":{"type":"array","items":{"type":"object","properties":{
            "number":{"type":"integer"},"revision":{"type":"integer"}
        },"required":["number","revision"],"additionalProperties":false}},
        "body":{"type":"string"},
        "stream":{"type":"integer"},
        "global":{"type":"boolean"}
    },"required":["change","entries"],"additionalProperties":false}})
}

pub(super) async fn write(
    g: &Grant,
    stream: Option<i32>,
    project: bool,
    changes: Option<Value>,
) -> Result<String, String> {
    if !g.plans_in_chat() {
        return Err(PLANNER.into());
    }
    if stream.is_some() == project {
        return Err("Name the one list: stream with its number, or project true.".into());
    }
    let sent: Vec<Sent> =
        serde_json::from_value(changes.unwrap_or_default()).map_err(|_| SHAPE.to_owned())?;
    let mut changes = Vec::new();
    for s in sent {
        if s.stream.is_some() != (s.change == Act::Move) {
            return Err("A move takes stream, 0 for the whole project, and no other change does.".into());
        }
        if s.global && s.change != Act::Preference {
            return Err("Only a preference can be global.".into());
        }
        changes.push(Change {
            act: s.change,
            entries: s.entries.iter().map(|e| (e.number, e.revision)).collect(),
            body: s.body,
            stream: s.stream.filter(|n| *n != 0),
            global: s.global,
        });
    }
    let clean_up = CleanUp {
        project: g.project,
        login: &g.login,
        role: &g.role,
        run: g.run,
        stream,
        changes: &changes,
    };
    decisions::clean_up(&g.app, &clean_up).await
}
