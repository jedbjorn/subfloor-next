//! What the person does with a question: answer it, hand it back or put it
//! off as a flag. A submission is saved whole before any agent hears of it.
use super::{Choice, clip, number, wake_soon};
use crate::{
    Api, App,
    auth::Operator,
    bad, conflict,
    held::plain,
    planning::{self, Flag},
    vault::detect::{At, Direction, Scope, seen},
};
use axum::{
    Json, Router,
    extract::{Extension, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction, types::Json as Db};
use uuid::Uuid;

type Tx = Transaction<'static, Postgres>;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/questions", get(list))
        .route("/api/questions/submit", post(submit))
}

#[derive(Deserialize)]
struct Whose {
    /// One project's questions; `ops` for the server's DevOps. Left out:
    /// what is open anywhere.
    project: Option<Uuid>,
    #[serde(default)]
    ops: bool,
}

/// Open questions, the ones put off whose flag is still open, and what was
/// settled in the last day or beside an open one, so a list keeps its shape
/// while it is worked on.
async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Query(scope): Query<Whose>,
) -> Api {
    let everywhere = scope.project.is_none() && !scope.ops;
    let items: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_agg(item ORDER BY created_at,position),'[]') FROM (
            SELECT asked_item(q.*)||jsonb_strip_nulls(jsonb_build_object('project_name',(SELECT name FROM projects WHERE id=q.project_id))) AS item,q.created_at,q.position
            FROM questions q
            WHERE q.owner_login=$1 AND ($3 OR q.project_id IS NOT DISTINCT FROM $2)
              AND (EXISTS(SELECT FROM members m WHERE m.project_id=q.project_id AND m.login=$1)
                   OR (q.project_id IS NULL AND $1='local'))
              AND (q.status='open' OR (NOT $3 AND (q.closed_at>now()-interval '1 day'
                   OR EXISTS(SELECT FROM questions o WHERE o.conversation_id=q.conversation_id AND o.list=q.list AND o.status='open')
                   OR (q.status='deferred' AND (q.project_id IS NULL
                       OR EXISTS(SELECT FROM flags f WHERE f.id=q.flag_id AND NOT f.resolved))))))
            ORDER BY q.status='open' DESC,q.changed_at DESC LIMIT 500) t",
    )
    .bind(&login)
    .bind(scope.project)
    .bind(everywhere)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(json!({ "questions": items })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    /// A retry of the same submission changes nothing.
    id: Uuid,
    /// The chat the person is in: an answer whose asker has ended goes there.
    conversation: Option<Uuid>,
    #[serde(default)]
    answers: Vec<Given>,
    /// Put off: a low-priority flag, and the agent goes on without it.
    #[serde(default)]
    defer: Vec<Later>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Given {
    id: Uuid,
    version: i32,
    choice: Option<usize>,
    #[serde(default)]
    comment: String,
    /// "You decide": the agent takes the choice it recommended.
    #[serde(default)]
    agent: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Later {
    id: Uuid,
    version: i32,
    #[serde(default)]
    comment: String,
}

enum Way {
    Answer(Option<usize>),
    Agent,
    Defer,
}

#[derive(sqlx::FromRow)]
struct Asked {
    id: Uuid,
    version: i32,
    number: i64,
    project_id: Option<Uuid>,
    role: String,
    conversation_id: Option<Uuid>,
    chat: Option<String>,
    run_id: Option<Uuid>,
    feature_id: Option<Uuid>,
    topic: String,
    body: String,
    options: Db<Vec<Choice>>,
    status: String,
    submission: Option<Uuid>,
    flag_id: Option<Uuid>,
    missed: bool,
    asked_on: String,
}

const ASKED: &str = "SELECT q.id,q.version,q.number,q.project_id,q.role,q.conversation_id,
        (SELECT title FROM conversations WHERE id=q.conversation_id) AS chat,q.run_id,
        (SELECT f.id FROM features f WHERE f.id=q.feature_id AND f.project_id=q.project_id) AS feature_id,
        q.topic,q.body,q.options,q.status,q.submission,q.flag_id,q.missed_at IS NOT NULL AS missed,
        to_char(q.created_at AT TIME ZONE 'UTC','YYYY-MM-DD') AS asked_on
     FROM questions q WHERE q.id=ANY($1) AND q.owner_login=$2
       AND (EXISTS(SELECT FROM members m WHERE m.project_id=q.project_id AND m.login=$2)
            OR (q.project_id IS NULL AND $2='local'))
     ORDER BY q.created_at,q.position FOR UPDATE OF q";

/// The person's comment as they typed it, with plain line breaks only.
fn comment(text: &str) -> Api<String> {
    let text = text.replace("\r\n", "\n");
    let text = text.trim();
    if text.len() > 4096 || !text.split('\n').all(|l| plain(l, 4096)) {
        return Err(bad("Shorten the comment to 4 KiB of plain text."));
    }
    Ok(text.to_owned())
}

async fn submit(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(s): Json<Submission>,
) -> Api {
    submission(&app, &login, s, false).await
}

/// The person's words for DEV, given to their planner: the answer to the
/// open question of this work's chat that the planner names.
pub(crate) async fn pass_on(
    app: &App,
    login: &str,
    run: Uuid,
    question: &Value,
    text: &str,
) -> Api<()> {
    let gone = || conflict("That is not an open question there.");
    let n = number(question).ok_or_else(gone)?;
    let (id, version, options) = sqlx::query_as::<_, (Uuid, i32, Db<Vec<Choice>>)>(
        "SELECT q.id,q.version,q.options FROM questions q JOIN waiting_questions w ON w.id=q.id
         WHERE q.number=$1 AND q.owner_login=$2
           AND q.conversation_id=(SELECT conversation_id FROM runs WHERE id=$3)",
    )
    .bind(n)
    .bind(login)
    .bind(run)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(gone)?;
    let choice = options
        .iter()
        .position(|o| o.label.trim().eq_ignore_ascii_case(text.trim()));
    let given = Given {
        id,
        version,
        choice,
        comment: if choice.is_none() {
            text.into()
        } else {
            String::new()
        },
        agent: false,
    };
    let _ = submission(
        app,
        login,
        Submission {
            id: Uuid::new_v4(),
            conversation: None,
            answers: vec![given],
            defer: Vec::new(),
        },
        true,
    )
    .await?;
    Ok(())
}

/// `passed_on`: another role answers for the person, in its own words.
async fn submission(app: &App, login: &str, s: Submission, passed_on: bool) -> Api {
    let mut ways = Vec::new();
    for a in &s.answers {
        let text = comment(&a.comment)?;
        let way = match (a.agent, a.choice) {
            (true, None) => Way::Agent,
            (false, choice) if choice.is_some() || !text.is_empty() => Way::Answer(choice),
            _ => return Err(bad("Choose an answer or write a comment.")),
        };
        ways.push((a.id, way, text, a.version));
    }
    for d in &s.defer {
        ways.push((d.id, Way::Defer, comment(&d.comment)?, d.version));
    }
    let ids: Vec<Uuid> = ways.iter().map(|w| w.0).collect();
    let distinct: std::collections::HashSet<_> = ids.iter().collect();
    if s.id.is_nil() || ids.is_empty() || ids.len() > 200 || distinct.len() != ids.len() {
        return Err(bad("Answer each question once."));
    }
    let project: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM questions WHERE id=$1 AND owner_login=$2")
            .bind(ids[0])
            .bind(login)
            .fetch_one(&app.db)
            .await?;
    // Flags are written under the project's own edit lock.
    let mut tx = match project {
        Some(id) => planning::editing(app, id, login).await?,
        None => app.db.begin().await?,
    };
    let rows = sqlx::query_as::<_, Asked>(ASKED)
        .bind(&ids)
        .bind(login)
        .fetch_all(&mut *tx)
        .await?;
    if rows.len() != ids.len() || rows.iter().any(|q| q.project_id != project) {
        return Err(crate::ApiError(
            axum::http::StatusCode::NOT_FOUND,
            "These questions are unavailable. Refresh and try again.".into(),
        ));
    }
    // An answer to another wording, or to choices that stood elsewhere, is
    // no answer to this one. Nothing is sent, so the person looks first.
    let changed = |q: &Asked| ways.iter().any(|w| w.0 == q.id && w.3 != q.version);
    if rows.iter().any(|q| q.status == "open" && changed(q)) {
        return Err(conflict(if ids.len() == 1 {
            "This question changed. Look at it again before you answer."
        } else {
            "A question changed. Look at it again before you send."
        }));
    }
    let mut settled: Vec<(Asked, Value)> = Vec::new();
    let mut repeated = false;
    for q in rows {
        let (_, way, text, _) = ways.iter().find(|w| w.0 == q.id).expect("asked by id");
        if q.submission == Some(s.id) {
            repeated = true;
            continue;
        }
        // Settled elsewhere meanwhile. A question that was put off can still
        // be answered, once.
        let open = q.status == "open" || (q.status == "deferred" && !matches!(way, Way::Defer));
        if !open {
            continue;
        }
        let item = settle(&mut tx, s.id, project, &q, way, text).await?;
        settled.push((q, item));
    }
    if settled.is_empty() && !repeated {
        return Err(conflict("These questions are settled already."));
    }
    save(&mut tx, &s, login, project, &settled, passed_on).await?;
    tx.commit().await?;
    app.changed();
    app.private_changed(login);
    for (_, _, text, _) in ways.iter().filter(|w| !w.2.is_empty()) {
        seen(
            At::new("chat message", Direction::Person).scope(Scope {
                project,
                chat: s.conversation,
                run: None,
            }),
            text,
        );
    }
    wake_soon();
    let states: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_agg(asked_item(q.*)),'[]') FROM questions q WHERE q.id=ANY($1) AND q.owner_login=$2",
    )
    .bind(&ids)
    .bind(login)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(json!({ "questions": states })))
}

/// Close one question and keep its flag in step. Returns what the chat shows.
async fn settle(
    tx: &mut Tx,
    submission: Uuid,
    project: Option<Uuid>,
    q: &Asked,
    way: &Way,
    text: &str,
) -> Api<Value> {
    let label = match way {
        Way::Answer(Some(n)) => Some(
            q.options
                .get(*n)
                .ok_or_else(|| bad("Choose one of the answers."))?
                .label
                .clone(),
        ),
        _ => None,
    };
    let (status, choice) = match way {
        Way::Answer(n) => ("answered", n.map(|n| n as i32)),
        Way::Agent => ("answered", None),
        Way::Defer => ("deferred", None),
    };
    let mut flag = q.flag_id;
    if let Some(project) = project {
        match (way, flag) {
            (Way::Defer, _) => flag = Some(raise(tx, project, q, text).await?),
            (_, Some(id)) => {
                let answer = match (way, &label) {
                    (Way::Agent, _) => format!("{} decides", name(&q.role)),
                    (_, Some(label)) if text.is_empty() => label.clone(),
                    (_, Some(label)) => format!("{label}. {text}"),
                    _ => text.to_owned(),
                };
                clear(tx, project, id, &answer).await?;
            }
            _ => {}
        }
    }
    sqlx::query(
        "UPDATE questions SET status=$2,choice=$3,comment=$4,handed_back=$5,flag_id=$6,submission=$7,
            closed_at=clock_timestamp(),changed_at=clock_timestamp() WHERE id=$1",
    )
    .bind(q.id)
    .bind(status)
    .bind(choice)
    .bind(text)
    .bind(matches!(way, Way::Agent))
    .bind(flag)
    .bind(submission)
    .execute(&mut **tx)
    .await?;
    let flag: Option<i32> = match flag.filter(|_| matches!(way, Way::Defer)) {
        Some(id) => {
            sqlx::query_scalar("SELECT number FROM flag_numbers WHERE flag_id=$1")
                .bind(id)
                .fetch_optional(&mut **tx)
                .await?
        }
        None => None,
    };
    let mut item = json!({"id":q.id,"number":q.number,"topic":q.topic,"question":q.body,
        "way":match way { Way::Answer(_) => "answer", Way::Agent => "agent", Way::Defer => "defer" }});
    if let Some(label) = label {
        item["answer"] = json!(label);
    }
    if !text.is_empty() {
        item["comment"] = json!(text);
    }
    if let Some(flag) = flag {
        item["flag"] = json!(flag);
    }
    Ok(item)
}

pub(super) fn name(role: &str) -> &str {
    if role == "OPS" { "DevOps" } else { role }
}

/// A question put off: a low-priority flag with everything it needs to make
/// sense by itself. It is answered from there too.
async fn raise(tx: &mut Tx, project: Uuid, q: &Asked, note: &str) -> Api<Uuid> {
    let mut body = format!("Question from {} on {}.", name(&q.role), q.asked_on);
    if q.body.len() > 200 {
        body += &format!("\n\n{}", q.body);
    }
    if !q.options.is_empty() {
        body.push('\n');
        for (i, o) in q.options.iter().enumerate() {
            body += &format!("\n{}. {}", i + 1, o.label);
            if o.recommended {
                body += " (recommended)";
            }
            if !o.description.is_empty() {
                body += &format!(": {}", o.description);
            }
        }
    }
    if !note.is_empty() {
        body += &format!("\n\nPut off with: {note}");
    }
    let flag = Flag {
        id: None,
        revision: None,
        title: clip(&q.body, 200),
        body,
        feature_id: q.feature_id,
        resolved: false,
        priority: Some("low".into()),
        // A feature brings its stream. Without one PLN files the flag.
        stream_id: None,
        next_up: Some("you".into()),
        reported: None,
    };
    planning::save_flag_in(tx, project, flag).await
}

/// The answer resolves its flag. One already resolved or gone stays as it is.
async fn clear(tx: &mut Tx, project: Uuid, id: Uuid, answer: &str) -> Api<()> {
    let Some((revision, title, body, feature_id)) =
        sqlx::query_as::<_, (i32, String, String, Option<Uuid>)>(
            "SELECT revision,title,body,feature_id FROM flags WHERE id=$1 AND project_id=$2 AND NOT resolved",
        )
        .bind(id)
        .bind(project)
        .fetch_optional(&mut **tx)
        .await?
    else {
        return Ok(());
    };
    let flag = Flag {
        id: Some(id),
        revision: Some(revision),
        title,
        body: clip(&format!("{}\n\nAnswered: {answer}", body.trim_end()), 16384),
        feature_id,
        resolved: true,
        priority: None,
        stream_id: None,
        next_up: None,
        reported: None,
    };
    planning::save_flag_in(tx, project, flag).await?;
    Ok(())
}

/// One note for each turn that asked, kept until an agent has it.
async fn save(
    tx: &mut Tx,
    s: &Submission,
    login: &str,
    project: Option<Uuid>,
    settled: &[(Asked, Value)],
    passed_on: bool,
) -> Api<()> {
    let mut askers: Vec<(Option<Uuid>, Option<Uuid>, &str)> = Vec::new();
    for (q, _) in settled {
        let asker = (q.run_id, q.conversation_id, q.role.as_str());
        if !askers.contains(&asker) {
            askers.push(asker);
        }
    }
    for (run, chat, role) in askers {
        let own: Vec<_> = settled
            .iter()
            .filter(|(q, _)| (q.run_id, q.conversation_id, q.role.as_str()) == (run, chat, role))
            .collect();
        // The chat the person is in, when it is this role's: they see the
        // agent carry on. Otherwise the one that asked.
        let here: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM conversations WHERE id=$1 AND owner_login=$2 AND project_id IS NOT DISTINCT FROM $3 AND role=$4",
        )
        .bind(s.conversation)
        .bind(login)
        .bind(project)
        .bind(role)
        .fetch_optional(&mut **tx)
        .await?;
        let target = here.or(chat);
        let title = own[0].0.chat.clone().unwrap_or_default();
        let from = (target != chat || chat.is_none()).then(|| {
            let on = &own[0].0.asked_on;
            if title.is_empty() {
                format!("asked on {on} in a chat that is gone")
            } else {
                format!("asked on {on} in the chat {}", json!(clip(&title, 80)))
            }
        });
        let body = note(&own, from.as_deref());
        let items: Vec<&Value> = own.iter().map(|(_, item)| item).collect();
        let ids: Vec<Uuid> = own.iter().map(|(q, _)| q.id).collect();
        sqlx::query(
            "INSERT INTO question_answers(submission,owner_login,project_id,role,asked_run,conversation_id,title,body,items,questions,passed_on)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
        )
        .bind(s.id)
        .bind(login)
        .bind(project)
        .bind(role)
        .bind(run)
        .bind(target)
        .bind(if title.is_empty() { clip(&own[0].0.body, 78) } else { title })
        .bind(body)
        .bind(json!(items))
        .bind(ids)
        .bind(passed_on)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// What the agent reads: each question with what became of it.
fn note(own: &[&(Asked, Value)], from: Option<&str>) -> String {
    let mut text = String::from("The person went through your questions");
    if let Some(from) = from {
        text += &format!(" ({from})");
    }
    text += ":\n";
    for (q, item) in own {
        text += &format!("- Q{} {}\n  ", q.number, json!(q.body));
        let words = item["comment"].as_str().unwrap_or_default();
        text += &match (item["way"].as_str(), item["answer"].as_str()) {
            (Some("agent"), _) => {
                let mut line = match q.options.iter().find(|o| o.recommended) {
                    Some(o) => format!(
                        "You decide. Take the choice you recommended ({}) and say so at the end.",
                        json!(o.label)
                    ),
                    None => "You decide. Say at the end what you chose.".into(),
                };
                if !words.is_empty() {
                    line += &format!(" Comment: {}", json!(words));
                }
                line
            }
            (Some("defer"), _) => {
                let mut line = match item["flag"].as_i64() {
                    Some(n) => format!("Put off (flag #{n}). Go on without that part."),
                    None => "Put off. Go on without that part.".into(),
                };
                if !words.is_empty() {
                    line += &format!(" Comment: {}", json!(words));
                }
                line
            }
            (_, Some(label)) if words.is_empty() => format!("Answer: {}", json!(label)),
            (_, Some(label)) => format!("Answer: {} Comment: {}", json!(label), json!(words)),
            _ => format!("Answer: {}", json!(words)),
        };
        if q.missed && item["way"] != "defer" {
            text += " You already went on without it, so take it as a correction.";
        }
        text.push('\n');
    }
    text + "Go on with what waited for this. An answer settles its question; it gives no permission you did not have."
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(missed: bool) -> Asked {
        Asked {
            id: Uuid::new_v4(),
            version: 1,
            number: 57,
            project_id: None,
            role: "PLN".into(),
            conversation_id: None,
            chat: None,
            run_id: None,
            feature_id: None,
            topic: "Data".into(),
            body: "Which database?".into(),
            options: Db(vec![
                Choice {
                    label: "SQLite".into(),
                    description: String::new(),
                    recommended: true,
                },
                Choice {
                    label: "Postgres".into(),
                    description: String::new(),
                    recommended: false,
                },
            ]),
            status: "open".into(),
            submission: None,
            flag_id: None,
            missed,
            asked_on: "2026-12-20".into(),
        }
    }

    #[test]
    fn the_note_says_what_became_of_each_question() {
        let say = |missed, item: Value| note(&[&(asked(missed), item)], None);
        let text = say(
            false,
            json!({"way":"answer","answer":"Postgres","comment":"Keep it small"}),
        );
        assert!(text.contains(
            "- Q57 \"Which database?\"\n  Answer: \"Postgres\" Comment: \"Keep it small\"\n"
        ));
        assert!(
            say(false, json!({"way":"agent"})).contains("the choice you recommended (\"SQLite\")")
        );
        assert!(
            say(false, json!({"way":"defer","flag":87}))
                .contains("Put off (flag #87). Go on without")
        );
        assert!(
            say(true, json!({"way":"answer","answer":"Postgres"}))
                .contains("take it as a correction")
        );
        assert!(!say(true, json!({"way":"defer"})).contains("correction"));
    }

    #[test]
    fn a_comment_may_have_lines_and_nothing_hidden() {
        assert_eq!(comment(" one\r\ntwo ").ok().as_deref(), Some("one\ntwo"));
        assert!(comment("a\u{202e}b").is_err());
        assert!(comment(&"x".repeat(4097)).is_err());
    }
}
