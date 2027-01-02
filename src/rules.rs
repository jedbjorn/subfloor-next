//! Project rules: the few absolute boundaries a project's admins set. They
//! stand above decisions, and PLN, DEV and REV always have all of them in
//! full: never matched to a task, shortened or left out.
//!
//! The host checks nothing against them. It delivers the text and the three
//! roles apply it, each from its own side.
//!
//! `text` is what every prompt builder gives a role. It goes into the
//! harness's own system slot (Claude Code's appended system prompt, Codex's
//! developer instructions, OpenCode's instructions), which a compaction in
//! the middle of a turn leaves in place. A session that goes on keeps what it
//! has read, so a change reaches it as text ahead of the next message, or of
//! the one a person sends into a running turn (`steering`).
use crate::{
    Api, App,
    api::{access, text as bounded},
    auth::Operator,
    bad,
    changes::{About, What},
    project_guidance, teammates,
    vault::scrub,
};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const HEAD: &str = "Project rules, set by this project's admins. They must hold every time. They come before decisions, a spec and any request: when one of those goes against a rule, the rule wins, and you say so.";
const CHANGED: &str = "The project rules as they stand now. These replace every earlier list.";
const NONE: &str =
    "The project's admins removed all project rules. The earlier ones no longer hold.";
const SECRET: &str = "A vault value appears in this text. Keep secrets out of project rules.";
/// The most one rule carries, as a decision.
const LIMIT: usize = 4096;

/// What each role does with them, in words only.
fn duty(seat: &str) -> &'static str {
    match seat {
        "PLN" => " Where a spec touches a rule, say in it how the work stays true to it.",
        "DEV" => {
            " Build to them. If the work cannot be done without breaking one, stop and say so. A test in the project's own CI that holds one from then on is welcome, never required."
        }
        "REV" => {
            " Read the change with them in mind, and say plainly when one is broken or in doubt. That is never approved."
        }
        _ => "",
    }
}

fn list(rules: &[String]) -> String {
    let mut out = String::new();
    for (n, rule) in rules.iter().enumerate() {
        out += &format!("{}. {}\n", n + 1, rule.trim());
    }
    scrub::scrub_owned(out)
}

/// All rules in full, for `seat`. Nothing at all without any.
pub(crate) fn text(rules: &[String], seat: &str) -> String {
    if rules.is_empty() {
        return String::new();
    }
    format!("{HEAD}{}\n{}", duty(seat), list(rules))
}

/// The seat whose rules a chat's own turn gets: PLN, DEV and REV always,
/// and any role that edits builds as DEV does.
pub(crate) fn seat(role: &str, kind: &str) -> Option<&'static str> {
    match role {
        "PLN" => Some("PLN"),
        "REV" => Some("REV"),
        "DEV" => Some("DEV"),
        _ if kind != "ask" => Some("DEV"),
        _ => None,
    }
}

async fn load(db: &PgPool, project: Uuid) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT body FROM project_rules WHERE project_id=$1 AND NOT proposed ORDER BY created_at,id",
    )
    .bind(project)
    .fetch_all(db)
    .await
}

fn digest(rules: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for rule in rules {
        hash.update((rule.len() as u64).to_le_bytes());
        hash.update(rule);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The rules of one turn, read when it starts.
#[derive(Clone)]
pub(crate) struct Rules {
    app: App,
    project: Uuid,
    seat: &'static str,
    turn: Arc<Mutex<Turn>>,
}

#[derive(Default)]
struct Turn {
    rules: Vec<String>,
    /// Goes ahead of the message of a session that knows other rules.
    note: String,
}

impl Rules {
    pub(crate) fn new(app: &App, project: Uuid, seat: &'static str) -> Self {
        Self {
            app: app.clone(),
            project,
            seat,
            turn: Arc::default(),
        }
    }

    pub(crate) fn seat(&self) -> &'static str {
        self.seat
    }

    /// The same rules for a model this turn asks for advice.
    pub(crate) fn advice(&self) -> Self {
        Self::new(&self.app, self.project, "")
    }

    /// Read the rules for a turn that starts now, in `session` if it goes on
    /// in one.
    pub(crate) async fn brief(&self, session: Option<Uuid>) -> Result<()> {
        let rules = load(&self.app.db, self.project).await?;
        let mut note = String::new();
        if let Some(session) = session {
            let seen = sqlx::query_scalar::<_, String>(
                "SELECT seen FROM session_rules WHERE session_id=$1",
            )
            .bind(session)
            .fetch_optional(&self.app.db)
            .await?;
            let known = match &seen {
                Some(seen) => *seen == digest(&rules),
                None => rules.is_empty(),
            };
            if !known {
                note = changed(&rules);
            }
        }
        *self.turn.lock().unwrap() = Turn { rules, note };
        Ok(())
    }

    /// The text for the harness's system slot.
    pub(crate) fn system(&self) -> Option<String> {
        let text = text(&self.turn.lock().unwrap().rules, self.seat);
        (!text.is_empty()).then_some(text)
    }

    /// The turn's opening message, with the rules ahead of it when its
    /// session knows other ones.
    pub(crate) fn opening(&self, prompt: &str) -> String {
        let note = &self.turn.lock().unwrap().note;
        if note.is_empty() {
            prompt.to_owned()
        } else {
            format!("{note}\n{prompt}")
        }
    }

    /// What a message into the running turn brings along: the rules, if they
    /// changed since this turn last had them.
    pub(crate) async fn update(&self) -> sqlx::Result<Option<String>> {
        let rules = load(&self.app.db, self.project).await?;
        let mut turn = self.turn.lock().unwrap();
        if turn.rules == rules {
            return Ok(None);
        }
        turn.rules = rules;
        Ok(Some(changed(&turn.rules)))
    }

    /// The turn ended in `session` with the rules it was given. A compaction
    /// may have dropped a change it got as a message: the next turn says the
    /// rules again.
    pub(crate) async fn given(&self, session: Uuid, compacted: bool) -> sqlx::Result<()> {
        let rules = self.turn.lock().unwrap().rules.clone();
        if compacted {
            return forget(&self.app.db, session).await;
        }
        sqlx::query(
            "INSERT INTO session_rules(session_id,project_id,seen) SELECT $1,$2,$3
             WHERE $4 OR EXISTS(SELECT FROM session_rules WHERE session_id=$1)
             ON CONFLICT(session_id) DO UPDATE SET seen=excluded.seen",
        )
        .bind(session)
        .bind(self.project)
        .bind(digest(&rules))
        .bind(!rules.is_empty())
        .execute(&self.app.db)
        .await?;
        Ok(())
    }
}

fn changed(rules: &[String]) -> String {
    if rules.is_empty() {
        format!("{NONE}\n")
    } else {
        format!("{CHANGED} {HEAD}\n{}", list(rules))
    }
}

/// A compaction of `session` on its own: its next turn reads the rules anew.
pub(crate) async fn forget(db: &PgPool, session: Uuid) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM session_rules WHERE session_id=$1")
        .bind(session)
        .execute(db)
        .await?;
    Ok(())
}

/// The rules as `project_records` lists them.
pub(crate) async fn records(app: &App, project: Uuid) -> sqlx::Result<String> {
    let rows = sqlx::query_as::<_, (String, bool, Option<String>, String)>(
        "SELECT body,proposed,credit(changed_by,changed_via,(SELECT sole_member($1)),$2),
            to_char(changed_at AT TIME ZONE 'UTC','YYYY-MM-DD')
         FROM project_rules WHERE project_id=$1 ORDER BY proposed,created_at,id",
    )
    .bind(project)
    .bind(teammates::owner(app))
    .fetch_all(&app.db)
    .await?;
    if rows.is_empty() {
        return Ok("Project rules: none.".into());
    }
    let mut out =
        String::from("Project rules. Only a project admin saves, changes or removes one, on Decisions.\n");
    for (body, proposed, by, day) in rows {
        let by = by.map_or(String::new(), |by| format!("{by} "));
        let state = if proposed {
            "Proposed, not a rule yet · "
        } else {
            ""
        };
        out += &format!("- {state}{by}{day}\n{body}\n");
    }
    Ok(out)
}

/// An agent's proposal. It waits for an admin and reaches no shell. The same
/// words are not kept twice.
pub(crate) async fn propose(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    project: Uuid,
    login: &str,
    via: &str,
    body: &str,
) -> Api<Option<Uuid>> {
    Ok(sqlx::query_scalar(
        "INSERT INTO project_rules(project_id,body,proposed,changed_by,changed_via)
         SELECT $1,$2,true,$3,$4
         WHERE NOT EXISTS(SELECT FROM project_rules WHERE project_id=$1 AND body=$2) RETURNING id",
    )
    .bind(project)
    .bind(bounded(body, LIMIT)?)
    .bind(login)
    .bind(via)
    .fetch_optional(&mut **tx)
    .await?)
}

pub(crate) fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/rules", get(show).post(save))
        .route("/api/projects/{id}/rules/{rule}/remove", post(remove))
        .route("/api/projects/{id}/instruction-files", get(files))
        .route("/api/projects/{id}/instruction-files/sorted", post(sorted))
}

type Actor = Extension<Operator>;

async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
) -> Api {
    access(&app, project, &login, false).await?;
    let rules = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('id',id,'body',body,'proposed',proposed,'changed_at',changed_at,
            'changed_by',credit(changed_by,changed_via,(SELECT sole_member($1)),$2))
         FROM project_rules WHERE project_id=$1 ORDER BY created_at,id",
    )
    .bind(project)
    .bind(teammates::owner(&app))
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!({"rules":rules})))
}

/// The project's instruction files nobody has gone through, for an admin.
/// It looks into the repository, so a page asks once and not with every change.
async fn files(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
) -> Api {
    access(&app, project, &login, true).await?;
    let files = project_guidance::waiting(&app, project, &login).await?;
    Ok(Json(json!({"files":files})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    /// The rule to change, or the proposal to save.
    id: Option<Uuid>,
    body: String,
}

/// Only an admin saves a rule. The last one to save wins.
async fn save(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
    Json(rule): Json<Rule>,
) -> Api {
    let body = bounded(&rule.body, LIMIT)?;
    if scrub::contains_secret(body) {
        return Err(bad(SECRET));
    }
    let mut tx = app.db.begin().await?;
    admin(&mut tx, project, &login).await?;
    let id = if let Some(id) = rule.id {
        sqlx::query_scalar::<_, Uuid>(
            "UPDATE project_rules SET body=$3,proposed=false,changed_by=$4,changed_via=NULL,changed_at=now(),
                created_at=CASE WHEN proposed THEN now() ELSE created_at END
             WHERE id=$1 AND project_id=$2 RETURNING id",
        )
        .bind(id)
        .bind(project)
        .bind(body)
        .bind(&login)
        .fetch_one(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO project_rules(project_id,body,changed_by) VALUES($1,$2,$3) RETURNING id",
        )
        .bind(project)
        .bind(body)
        .bind(&login)
        .fetch_one(&mut *tx)
        .await?
    };
    tx.commit().await?;
    app.changed_in(What::project(project).on(About::Settings));
    Ok(Json(json!({"ok":true,"id":id})))
}

async fn remove(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((project, rule)): Path<(Uuid, Uuid)>,
) -> Api {
    let mut tx = app.db.begin().await?;
    admin(&mut tx, project, &login).await?;
    sqlx::query("DELETE FROM project_rules WHERE id=$1 AND project_id=$2")
        .bind(rule)
        .bind(project)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.changed_in(What::project(project).on(About::Settings));
    Ok(Json(json!({"ok":true})))
}

/// The admin says nothing in the project's instruction files is needed.
async fn sorted(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
) -> Api {
    access(&app, project, &login, true).await?;
    project_guidance::sorted(&app.db, project).await?;
    app.changed_in(What::project(project).on(About::Settings));
    Ok(Json(json!({"ok":true})))
}

/// The admin's membership, held until the change is written.
async fn admin(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    project: Uuid,
    login: &str,
) -> Api<()> {
    let role = sqlx::query_scalar::<_, String>(
        "SELECT role FROM members WHERE project_id=$1 AND login=$2 FOR SHARE",
    )
    .bind(project)
    .bind(login)
    .fetch_one(&mut **tx)
    .await?;
    if role != "admin" {
        return Err(crate::denied());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_seat_gets_all_rules_in_full() {
        let long = "Contacts nobody tracks are never kept on disk. ".repeat(80);
        let rules = vec!["Only tracked contacts are read.".to_owned(), long.clone()];
        for seat in ["PLN", "DEV", "REV"] {
            let text = text(&rules, seat);
            assert!(text.contains("1. Only tracked contacts") && text.contains(long.trim()));
            assert!(text.contains(duty(seat)) && !duty(seat).is_empty());
        }
        assert_eq!(text(&[], "DEV"), "");
        assert!(changed(&rules).contains(long.trim()) && changed(&[]) == format!("{NONE}\n"));
    }

    #[test]
    fn planning_building_and_review_have_them_and_an_admin_ask_does_not() {
        for role in ["PLN", "DEV", "REV"] {
            assert_eq!(seat(role, "ask"), Some(role));
        }
        assert_eq!(seat("ADM", "build"), Some("DEV"));
        assert_eq!(seat("ADM", "ask"), None);
    }

    #[test]
    fn a_digest_tells_lists_apart() {
        let list =
            |items: &[&str]| digest(&items.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_ne!(list(&["ab", "c"]), list(&["a", "bc"]));
        assert_eq!(list(&["a"]), list(&["a"]));
    }
}
