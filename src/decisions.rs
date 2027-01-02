//! What a person settles in chat is theirs and in force when it is filed.
//! Filing checks the shape, attaches what the person said as evidence by
//! reference and queues the background pass, all in one transaction, without
//! a model. Nobody approves an entry and nothing drops it. `store` holds the
//! entries and every change to them; this file is filing, the person's own
//! messages, the server's setting and the routes. `worker` is the background
//! pass on an entry after the chat has gone on: what Jev is asked (`packets`),
//! what the answers amount to (`lines`), and the pass on a long record
//! (`record`). `given` is what work is given of them: a new session's lists
//! and the note of what changed for a chat that keeps its session.
mod cases;
pub(crate) mod given;
pub(crate) mod jev;
mod lines;
mod packets;
mod record;
pub(crate) mod store;
pub(crate) mod worker;

use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad,
    changes::{About, What},
    denied, handoff, launch,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use store::Source;
use uuid::Uuid;

type Tx<'a> = Transaction<'a, Postgres>;

macro_rules! decision_guidance {
    () => {
        "Record what the person settled that would change a future agent's choices a month from now. If unsure, skip it. Use record_decision for a new or changed approach, requirement, prohibition, constraint or strong stance about what is built. It belongs to the stream of this chat's feature, so it holds for later work in that area; set project when it is about the whole project. Use record_preference for how the person wants their agents to work with them. It holds in this project; set global when their words say everywhere. Skip routine orders, tasks, bugs, observations, spec details, tentative ideas, repeats and your own choices. Write their intent with its conditions as one line in body (280 characters maximum), in your words or theirs. Do not quote them: the app attaches what they said. No private details. It is in force at once. Never ask for a confirmation or repeat the receipt."
    };
}
pub(crate) use decision_guidance;

/// The skill of a clean-up of one list with the planner.
const CLEAN_UP: &str = "decisions-maintenance";
const UNSAID: &str = "Only what the person said in this chat can be recorded.";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/server/decisions", get(settings).post(set))
        .route("/api/server/decisions/log", get(totals))
        .route("/api/server/decisions/cases", post(cases::run))
        .route("/api/entries/log", get(own_log))
        .route("/api/entries/{id}", get(read).post(edit))
        .route("/api/entries/{id}/retire", post(retire))
        .route("/api/entries/{id}/again", post(again))
        .route("/api/entries/receipts/{id}/undo", post(undo))
        .route("/api/projects/{id}/entries/retired", get(retired))
        .route("/api/projects/{id}/entries", get(summaries))
        .route("/api/projects/{id}/entry-bodies", get(bodies))
}

/// One filing from a chat or from a step of reviewed work.
pub(crate) struct Filing<'a> {
    pub project: Uuid,
    pub login: &'a str,
    pub run: Uuid,
    pub role: &'a str,
    /// The chat's card. A decision that is not for the whole project belongs
    /// to its stream, and it stays on the decision as where it was made.
    pub feature: Option<Uuid>,
    pub body: &'a str,
    pub preference: bool,
    /// The whole project for a decision, all their projects for a preference.
    pub wide: bool,
}

/// File an entry. It is in force when this returns, with the person's own
/// messages of the turn as its evidence. No model is asked and nothing waits.
/// The answer says what was saved, and what the lead has to say about it.
pub(crate) async fn file(app: &App, f: &Filing<'_>) -> Result<String, String> {
    // Line breaks are the model's layout, never a reason to lose the entry.
    let body = f.body.split_whitespace().collect::<Vec<_>>().join(" ");
    let f = &Filing { body: &body, ..*f };
    if !store::one_line(f.body) {
        return Err(format!(
            "Not recorded. Send it as one line of at most 280 characters. It has {}.",
            f.body.chars().count()
        ));
    }
    let sources = said(&app.db, f.run).await.map_err(failed)?;
    if sources.is_empty() {
        return Err(UNSAID.into());
    }
    let refused = |e: crate::ApiError| crate::records::refusal(&e);
    let mut tx = app.db.begin().await.map_err(|e| refused(e.into()))?;
    let (id, number, new) = store::file(&mut tx, f, &sources).await.map_err(refused)?;
    let (kind, title, what, say) = match (f.preference, f.wide) {
        (false, _) => (
            "decision",
            "Decision recorded",
            format!("Decision #{}", number.unwrap_or_default()),
            "",
        ),
        (true, false) => (
            "preference",
            "Project preference recorded",
            "Preference for this project".into(),
            " Say in one sentence that it is recorded for this project and can hold in all their projects if they say so. Do not ask and do not wait.",
        ),
        (true, true) => (
            "preference",
            "Global preference recorded",
            "Preference for all their projects".into(),
            " Say so in one sentence.",
        ),
    };
    // The same words again, as after an answer that got lost: recorded once.
    if !new {
        tx.commit().await.map_err(|e| refused(e.into()))?;
        return Ok(format!("{what} is recorded already, in force: {body}"));
    }
    // The line under the reply. It never holds the statement or the chat.
    sqlx::query(
        "INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,title,number)
         VALUES($1,$2,$3,$4,$5,'noted',$6,$7)",
    )
    .bind(f.run)
    .bind(f.project)
    .bind(f.role)
    .bind(kind)
    .bind(id)
    .bind(title)
    .bind(number)
    .execute(&mut *tx)
    .await
    .map_err(|e| refused(e.into()))?;
    tx.commit().await.map_err(|e| refused(e.into()))?;
    if f.preference {
        app.private_changed_in(f.login, What::about(About::Decisions));
    } else {
        app.changed_in(What::project(f.project).on(About::Decisions));
    }
    // The line under the reply.
    app.private_changed_in(f.login, What::of(f.run));
    Ok(format!("{what} recorded, in force: {body}{say}"))
}

/// Something the person wrote in this chat.
pub(crate) struct Message {
    source: String,
    pub(crate) text: String,
    /// The turn it belongs to.
    pub(crate) run: Uuid,
    /// That turn is an ordinary one: not reviewed work, where PLN may pass
    /// on the person's words in its own.
    pub(crate) plain: bool,
}

/// The person's own messages in the chat of `run`, newest first: what they
/// sent, live updates and answers to questions. A turn the host or another
/// role started, a message or an answer a role passed on, a launch form a role
/// filled in, what stands in for a message without words and generated reviews
/// carry other words and are left out.
pub(crate) async fn messages(db: &PgPool, run: Uuid) -> sqlx::Result<Vec<Message>> {
    read_messages(db, &[run], false).await
}

/// Looking up a stored source must also work in long conversations where
/// the original run has fallen out of the recent turns used for capture.
async fn read_messages(db: &PgPool, runs: &[Uuid], only_run: bool) -> sqlx::Result<Vec<Message>> {
    type Row = (
        String,
        Uuid,
        String,
        Option<String>,
        Option<Value>,
        Uuid,
        bool,
    );
    let rows = sqlx::query_as::<_, Row>(
        "SELECT history.* FROM unnest($1::uuid[]) AS t(target) CROSS JOIN LATERAL (
         WITH own AS (
            SELECT r.*,(SELECT right(b.answer,1500) FROM runs b WHERE b.conversation_id=r.conversation_id
                AND (b.created_at,b.id)<(r.created_at,r.id) ORDER BY b.created_at DESC,b.id DESC LIMIT 1) AS before
            FROM runs r JOIN run_requests q ON q.run_id=r.id
            WHERE r.conversation_id=(SELECT conversation_id FROM runs WHERE id=t.target)
              AND (NOT $2 OR r.id=t.target)
            ORDER BY r.created_at DESC,r.id DESC LIMIT 200)
         SELECT source,id,body,before,answers,m.run,(SELECT delivery IS NULL AND sprint_run IS NULL FROM runs WHERE runs.id=m.run)
         FROM (
            SELECT 'prompt' AS source,id,prompt AS body,before,NULL::jsonb AS answers,created_at,id AS run FROM own
            WHERE role_message IS NULL AND job_parent IS NULL AND NOT unspoken
              AND NOT EXISTS(SELECT FROM run_requests q WHERE q.run_id=own.id AND q.sprint_go)
              AND NOT EXISTS(SELECT FROM spec_reviews s WHERE s.run_id=own.id)
              AND NOT EXISTS(SELECT FROM stream_splits s WHERE s.run_id=own.id)
              AND NOT EXISTS(SELECT FROM launch_proposals l WHERE l.launched_run=own.id)
              AND NOT EXISTS(SELECT FROM question_answers a WHERE a.run_id=own.id AND a.place='woke')
            UNION ALL SELECT 'input',i.id,i.body,NULL,NULL,i.created_at,i.run_id
            FROM run_inputs i JOIN runs r ON r.id=i.run_id
            WHERE r.conversation_id=(SELECT conversation_id FROM runs WHERE id=t.target) AND NOT i.passed_on AND NOT i.unspoken
              AND NOT EXISTS(SELECT FROM question_answers a WHERE a.id=i.id)
            UNION ALL SELECT 'question',q.id,concat_ws(E'\n',q.options->q.choice->>'label',nullif(q.comment,'')),q.body,NULL,
                q.closed_at,coalesce(a.run_id,a.asked_run)
            FROM question_answers a JOIN questions q ON q.id=ANY(a.questions) AND q.submission=a.submission
            JOIN runs r ON r.id=coalesce(a.run_id,a.asked_run)
            WHERE r.conversation_id=(SELECT conversation_id FROM runs WHERE id=t.target)
              AND q.status='answered' AND NOT q.handed_back AND NOT a.passed_on
            UNION ALL SELECT 'answer',q.id,'',NULL,jsonb_build_object('fields',q.fields,'answers',q.answers),q.submitted_at,q.run_id
            FROM run_questions q
            WHERE q.conversation_id=(SELECT conversation_id FROM runs WHERE id=t.target) AND q.answers IS NOT NULL
              AND NOT q.passed_on
         ) m WHERE NOT $2 OR m.run=t.target ORDER BY created_at DESC LIMIT 400) history",
    )
    .bind(runs)
    .bind(only_run)
    .fetch_all(db)
    .await?;
    let offered = handoff::lines(db, runs).await?;
    let mut all = Vec::new();
    for (source, id, body, _, answers, run, plain) in rows {
        let Some(answers) = answers else {
            let lines = offered.get(if only_run { &run } else { &runs[0] });
            all.push(Message {
                source: format!("{source}:{id}"),
                text: launch::own_text(&body, lines.map_or(&[], Vec::as_slice)),
                run,
                plain,
            });
            continue;
        };
        for (i, text) in answered(&answers) {
            all.push(Message {
                source: format!("{source}:{id}:{i}"),
                text,
                run,
                plain,
            });
        }
    }
    Ok(all)
}

/// What the person picked and typed for each question.
fn answered(value: &Value) -> Vec<(usize, String)> {
    let empty = Vec::new();
    let fields = value["fields"].as_array().unwrap_or(&empty);
    let answers = value["answers"].as_array().unwrap_or(&empty);
    fields
        .iter()
        .zip(answers)
        .enumerate()
        .map(|(i, (field, answer))| {
            let mut said: Vec<&str> = answer["choices"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .filter_map(|c| field["options"][c.as_u64()? as usize]["label"].as_str())
                .collect();
            said.extend(answer["text"].as_str().filter(|t| !t.is_empty()));
            (i, said.join("\n"))
        })
        .collect()
}

/// What the person said for a filing in the turn of `run`, as references,
/// the oldest first: their own messages of that turn up to now. In an
/// ordinary turn without one, their newest own message in the chat before
/// it. The request that launched reviewed work is a role's text, so there
/// only live updates and answers count, and a step without one has none.
async fn said(db: &PgPool, run: Uuid) -> sqlx::Result<Vec<Source>> {
    let own: Vec<Message> = messages(db, run)
        .await?
        .into_iter()
        .filter(|m| !m.text.trim().is_empty())
        .filter(|m| m.plain || !m.source.starts_with("prompt:"))
        .collect();
    let source = |m: &Message| Source {
        run: m.run,
        message: m.source.clone(),
    };
    let mut now: Vec<Source> = own.iter().filter(|m| m.run == run).map(source).collect();
    now.reverse();
    if !now.is_empty() {
        return Ok(now);
    }
    let reviewed: bool =
        sqlx::query_scalar("SELECT delivery IS NOT NULL OR sprint_run IS NOT NULL FROM runs WHERE id=$1")
            .bind(run)
            .fetch_one(db)
            .await?;
    Ok(own.first().filter(|_| !reviewed).map(source).into_iter().collect())
}

/// What the person said about a clean-up in the turn of `run`: their own
/// messages since the one that asked for it, the oldest first.
async fn said_of_clean_up(db: &PgPool, run: Uuid) -> sqlx::Result<Vec<Source>> {
    let own = messages(db, run).await?;
    let asked = own
        .iter()
        .position(|m| crate::skills::asked_for(&m.text, CLEAN_UP))
        .unwrap_or(0);
    let since: Vec<Source> = (own[..asked].iter().rev())
        .filter(|m| !m.text.trim().is_empty())
        .map(|m| Source {
            run: m.run,
            message: m.source.clone(),
        })
        .collect();
    if since.is_empty() {
        return said(db, run).await;
    }
    Ok(since)
}

/// Write what a person and the planner agreed on for one of their lists.
pub(crate) async fn clean_up(app: &App, c: &store::CleanUp<'_>) -> Result<String, String> {
    let said = said_of_clean_up(&app.db, c.run).await.map_err(failed)?;
    store::clean_up(app, c, &said)
        .await
        .map_err(|e| crate::records::refusal(&e))
}

/// What references point to, read again from the owner's own chats in
/// projects they still have access to. A reference to a chat that is gone
/// or is someone else's yields nothing. Never copied into an entry.
pub(crate) async fn evidence(
    db: &PgPool,
    login: &str,
    sources: &[Source],
) -> sqlx::Result<Vec<(Source, String)>> {
    let runs: Vec<Uuid> = sources.iter().map(|s| s.run).collect();
    let own = sqlx::query_scalar::<_, Uuid>(
        "SELECT r.id FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=ANY($1) AND c.owner_login=$2",
    )
    .bind(runs)
    .bind(login)
    .fetch_all(db)
    .await?;
    let mut texts: std::collections::HashMap<_, _> = read_messages(db, &own, true)
        .await?
        .into_iter()
        .map(|m| ((m.run, m.source), m.text))
        .collect();
    Ok(sources
        .iter()
        .filter_map(|s| Some((s.clone(), texts.remove(&(s.run, s.message.clone()))?)))
        .collect())
}

fn failed(e: sqlx::Error) -> String {
    crate::records::refusal(&crate::ApiError::from(e))
}

/// Take links between features and decisions off the plan and add others.
/// Each feature that changed and the plan get a new revision, so an editor
/// that is open on them notices.
pub(crate) async fn relink(
    tx: &mut Tx<'_>,
    project: Uuid,
    off: &[(Uuid, Uuid)],
    on: &[(Uuid, Uuid)],
) -> sqlx::Result<()> {
    let split = |links: &[(Uuid, Uuid)]| links.iter().copied().unzip::<_, _, Vec<_>, Vec<_>>();
    let ((off, from), (on, to)) = (split(off), split(on));
    sqlx::query(
        "WITH removed AS (
            DELETE FROM feature_decisions fd USING unnest($2::uuid[],$3::uuid[]) l(feature,decision)
            WHERE fd.feature_id=l.feature AND fd.decision_id=l.decision RETURNING fd.feature_id
         ), added AS (
            INSERT INTO feature_decisions(feature_id,decision_id)
            SELECT f.id,l.decision FROM unnest($4::uuid[],$5::uuid[]) l(feature,decision)
            JOIN features f ON f.id=l.feature AND f.project_id=$1
            ON CONFLICT DO NOTHING RETURNING feature_id
         ), changed AS (
            UPDATE features SET revision=revision+1,updated_at=now()
            WHERE id IN (SELECT feature_id FROM removed UNION SELECT feature_id FROM added) RETURNING id
         )
         UPDATE projects SET plan_revision=plan_revision+1 WHERE id=$1 AND EXISTS(SELECT FROM changed)",
    )
    .bind(project)
    .bind(off)
    .bind(from)
    .bind(on)
    .bind(to)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

type Actor = Extension<Operator>;

// The server's setting.

/// The same switch and server key as the background pass.
pub(crate) async fn review_enabled(db: &PgPool) -> bool {
    sqlx::query_scalar(
        "SELECT jev AND EXISTS(SELECT FROM vault_entries
         WHERE kind=$1 AND project_id IS NULL AND sealed IS NOT NULL) FROM decision_settings",
    )
    .bind(jev::KIND)
    .fetch_one(db)
    .await
    .unwrap_or(false)
}

/// The decisions in force for this feature of the person the review runs
/// for, and nobody else's: those of its stream, those related to it, those
/// on its card and those of the whole project. One read as for one case or as taken back is left
/// out. Only Jev sees the words behind them, read by reference from that
/// person's own surviving messages.
pub(crate) async fn review_decisions(
    db: &PgPool,
    project: Uuid,
    run: Uuid,
    login: &str,
) -> sqlx::Result<Vec<Value>> {
    let rows = sqlx::query_as::<_, (i32, String, String, bool, sqlx::types::Json<Vec<Source>>)>(
        "SELECT n.number,decision_title(e.body),e.body,e.mark IS NOT NULL,e.sources
         FROM entries_given($3,$1) e JOIN decision_numbers n ON n.decision_id=e.id
         JOIN runs r ON r.id=$2
         LEFT JOIN features card ON card.id=r.feature_id
         LEFT JOIN decisions_for($3,$1,card.stream_id) held ON held.id=e.id
         WHERE e.kind='decision' AND coalesce(e.mark,'later')='later' AND (
            EXISTS(SELECT FROM feature_decisions f WHERE f.decision_id=e.id AND f.feature_id=r.feature_id)
            OR held.list IN ('stream','related')
            -- A longer record of the whole project that is on cards holds on those.
            OR (held.list='project' AND NOT EXISTS(SELECT FROM feature_decisions f WHERE f.decision_id=e.id)))
         ORDER BY n.number",
    )
    .bind(project)
    .bind(run)
    .bind(login)
    .fetch_all(db)
    .await?;
    let mut out = Vec::new();
    for (number, title, body, later, sources) in rows {
        let words: Vec<_> = evidence(db, login, &sources)
            .await?
            .iter()
            .map(|(_, text)| jev::clip(text, 4000))
            .collect();
        out.push(json!({"number":number,"title":title,"body":body,"later":later,"words":words}));
    }
    Ok(out)
}

async fn settings(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let key: Option<bool> = sqlx::query_scalar(
        "SELECT coalesce(check_status='rejected',false) FROM vault_entries
         WHERE kind=$1 AND project_id IS NULL AND sealed IS NOT NULL",
    )
    .bind(jev::KIND)
    .fetch_optional(&app.db)
    .await?;
    let key = match key {
        None => "missing",
        Some(true) => "rejected",
        Some(false) => "present",
    };
    let page = crate::vault::key_pages::key_page(jev::KIND);
    let (jev, limit): (bool, i32) = sqlx::query_as("SELECT jev,entry_limit FROM decision_settings")
        .fetch_one(&app.db)
        .await?;
    Ok(Json(
        json!({"jev": jev, "limit": limit, "key": key, "key_page": page}),
    ))
}

/// The switch for Jev, and how many entries each list holds. Lowering the
/// limit retires nothing here: a list comes down when it is next worked on.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Setting {
    jev: Option<bool>,
    limit: Option<i32>,
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Json(choice): Json<Setting>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    if choice.limit.is_some_and(|n| !(5..=50).contains(&n)) {
        return Err(bad("Each list holds 5 to 50 entries."));
    }
    sqlx::query("UPDATE decision_settings SET jev=coalesce($1,jev),entry_limit=coalesce($2,entry_limit)")
        .bind(choice.jev)
        .bind(choice.limit)
        .execute(&app.db)
        .await?;
    settings(State(app), Extension(Operator(login))).await
}

// A person's own entries.

async fn read(State(app): State<App>, Extension(Operator(login)): Actor, Path(id): Path<Uuid>) -> Api {
    Ok(Json(store::one(&app, &login, id).await?))
}

async fn edit(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(edit): Json<store::Edit>,
) -> Api {
    let now = store::edit(&app, &login, id, edit).await?;
    Ok(Json(store::one(&app, &login, now).await?))
}

async fn retire(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    store::retire_own(&app, &login, id).await?;
    Ok(Json(store::one(&app, &login, id).await?))
}

/// Try again, for a long record that was left as it is.
async fn again(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    store::again(&app, &login, id).await?;
    Ok(Json(store::one(&app, &login, id).await?))
}

async fn undo(State(app): State<App>, Extension(Operator(login)): Actor, Path(id): Path<Uuid>) -> Api {
    store::undo(&app, &login, id).await?;
    Ok(Json(json!({"ok":true})))
}

async fn retired(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
) -> Api {
    sqlx::query("SELECT FROM members WHERE project_id=$1 AND login=$2")
        .bind(project)
        .bind(&login)
        .fetch_one(&app.db)
        .await?;
    Ok(Json(store::retired(&app, &login, project).await?))
}

async fn summaries(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
    Query(list): Query<store::EntryList>,
) -> Api {
    crate::api::access(&app, project, &login, false).await?;
    Ok(Json(store::summaries(&app, &login, Some(project), &list).await?))
}

#[derive(Deserialize)]
struct BodyIds {
    ids: String,
}

async fn bodies(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
    Query(body): Query<BodyIds>,
) -> Api {
    crate::api::access(&app, project, &login, false).await?;
    let ids = body.ids.split(',').map(str::parse).collect::<Result<Vec<_>, _>>()
        .map_err(|_| bad("Unknown entry."))?;
    Ok(Json(store::bodies(&app, &login, project, &ids).await?))
}

#[derive(Deserialize)]
struct Scope {
    project: Option<Uuid>,
    /// Leave the rows out: a screen shows the counts only.
    #[serde(default)]
    counts: bool,
}

async fn own_log(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Query(scope): Query<Scope>,
) -> Api {
    if scope.counts {
        return Ok(Json(store::own_counts(&app.db, &login, scope.project).await?));
    }
    Ok(Json(store::own_log(&app.db, &login, scope.project).await?))
}

async fn totals(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    Ok(Json(json!({"totals": store::totals(&app.db).await?})))
}

#[cfg(test)]
mod tests;
