//! How much command access the coding harnesses get. Exactly two modes:
//! Approve for me (the shell is on; the harness's own
//! reviewer or sandbox stops risky commands and the host asks the person)
//! and Full access (no command approvals, no harness sandbox). A project
//! chooses one or follows the global default. In both, the credential mask
//! (runner/confine.rs), the vault and the key proxy stay, an Ask
//! cannot write project files (runner/confine.rs) and a review cannot write
//! the candidate it judges. The runners apply the mode per harness.
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad,
    changes::{About, What},
    denied,
};
use axum::{
    Json, Router,
    extract::{Extension, State},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Approve for me. The default for new and existing installs.
    #[default]
    Approve,
    /// Full access.
    Full,
}

impl Mode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "approve" => Some(Self::Approve),
            "full" => Some(Self::Full),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Full => "full",
        }
    }
}

/// Why a run has its mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Project,
    Server,
    /// Work launched with the per-sprint YOLO option runs with Full access.
    Yolo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Access {
    pub mode: Mode,
    pub source: Source,
}

impl Access {
    /// The one that allows less.
    pub fn narrower(self, other: Self) -> Self {
        if self.mode == Mode::Approve {
            self
        } else {
            other
        }
    }
}

/// The one place the effective mode is decided: YOLO work, else the
/// project's choice, else the global default.
pub fn resolve(project: Option<Mode>, server: Mode, force_full: bool) -> Access {
    if force_full {
        Access {
            mode: Mode::Full,
            source: Source::Yolo,
        }
    } else if let Some(mode) = project {
        Access {
            mode,
            source: Source::Project,
        }
    } else {
        Access {
            mode: server,
            source: Source::Server,
        }
    }
}

/// The global mode, else the suggested one (`Mode::default`).
pub async fn server_default(db: &sqlx::PgPool) -> sqlx::Result<Mode> {
    let mode = sqlx::query_scalar::<_, Option<String>>("SELECT mode FROM command_settings")
        .fetch_optional(db)
        .await?
        .flatten();
    Ok(mode.as_deref().and_then(Mode::parse).unwrap_or_default())
}

/// The mode for a launch. `force_full` is true for YOLO work.
pub async fn effective(
    db: &sqlx::PgPool,
    project: Option<Uuid>,
    force_full: bool,
) -> sqlx::Result<Access> {
    let chosen: Option<String> = match project {
        Some(id) => sqlx::query_scalar("SELECT commands FROM projects WHERE id=$1")
            .bind(id)
            .fetch_optional(db)
            .await?
            .flatten(),
        None => None,
    };
    let server = server_default(db).await?;
    Ok(resolve(
        chosen.as_deref().and_then(Mode::parse),
        server,
        force_full,
    ))
}

/// Record the run's mode for its detail.
pub async fn record(db: &sqlx::PgPool, run: Uuid, access: Access) -> sqlx::Result<()> {
    sqlx::query("UPDATE runs SET commands=$2 WHERE id=$1")
        .bind(run)
        .bind(json!(access))
        .execute(db)
        .await?;
    Ok(())
}

/// One line in the fixed instructions. It depends on the mode only, never
/// on the turn's kind, so alternating Ask and Build keeps the native
/// session; a change of mode hands it off once.
pub fn guidance(mode: Mode) -> &'static str {
    match mode {
        Mode::Approve => {
            "Commands: Approve for me. A risky one may be stopped and the host then asks the person. Never read, print or handle credentials: walk the person through sign-ins instead.\n"
        }
        Mode::Full => {
            "Commands: Full access, with no approvals. Never read, print or handle credentials: walk the person through sign-ins instead.\n"
        }
    }
}

// ---------- The global default (Global settings → Defaults) ----------

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/server/commands", get(show).post(set))
        .route("/api/runs/{id}/command", axum::routing::post(decide))
        .route("/api/projects/{id}/allowed-commands", get(allowed_here))
        .route(
            "/api/projects/{id}/allowed-commands/{command}/remove",
            axum::routing::post(forget),
        )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    allow: bool,
    /// Allow it from now on in this project as well.
    #[serde(default)]
    always: bool,
}

/// Whether the person whose turn this is always allows this command here.
pub(crate) async fn always_allowed(
    db: &sqlx::PgPool,
    run: Uuid,
    command: &str,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM allowed_commands a JOIN conversations c
             ON c.project_id=a.project_id AND c.owner_login=a.login
             JOIN runs r ON r.conversation_id=c.id WHERE r.id=$1 AND a.command=$2)",
    )
    .bind(run)
    .bind(command)
    .fetch_one(db)
    .await
}

/// The turn that follows a command allowed after its own turn had ended.
fn late(question: &str) -> String {
    format!(
        "The person allowed this command in Check in: {question}\nRun it now and finish the task."
    )
}

/// Whether this turn is the one that follows the person's late yes to exactly
/// this command. The words alone prove nothing: the question has to have run
/// out in this chat.
pub(crate) async fn allowed_later(job: &crate::runner::Job, command: &str) -> sqlx::Result<bool> {
    let Some(inbox) = &job.inbox else {
        return Ok(false);
    };
    let (prompt, asked) = sqlx::query_as::<_, (String, Vec<String>)>(
        "SELECT r.prompt,ARRAY(SELECT q.fields#>>'{0,question}' FROM run_questions q
             JOIN runs b ON b.id=q.run_id AND b.question_set_aside
             WHERE q.conversation_id=r.conversation_id AND q.run_id<>r.id AND q.status='expired'
               AND q.fields#>>'{0,header}'='Command' AND q.fields#>>'{0,command}'=$2)
         FROM runs r WHERE r.id=$1",
    )
    .bind(inbox.run)
    .bind(command)
    .fetch_one(&inbox.app.db)
    .await?;
    Ok(asked.iter().any(|question| prompt == late(question)))
}

/// Keep the person's "always" for this command in the turn's project.
pub(crate) async fn allow_always<'a>(
    db: impl sqlx::PgExecutor<'a>,
    run: Uuid,
    command: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO allowed_commands(project_id,login,command)
         SELECT c.project_id,c.owner_login,$2 FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 ON CONFLICT DO NOTHING",
    )
    .bind(run)
    .bind(command)
    .execute(db)
    .await?;
    Ok(())
}

/// The commands this person always allows in the project.
async fn allowed_here(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    axum::extract::Path(project): axum::extract::Path<Uuid>,
) -> Api {
    crate::api::access(&app, project, &login, false).await?;
    let list: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_agg(jsonb_build_object('id',id,'command',command) ORDER BY created_at DESC,id),'[]')
         FROM allowed_commands WHERE project_id=$1 AND login=$2",
    )
    .bind(project)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(list))
}

async fn forget(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    axum::extract::Path((project, id)): axum::extract::Path<(Uuid, Uuid)>,
) -> Api {
    crate::api::access(&app, project, &login, false).await?;
    sqlx::query("DELETE FROM allowed_commands WHERE project_id=$1 AND login=$2 AND id=$3")
        .bind(project)
        .bind(&login)
        .bind(id)
        .execute(&app.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

/// A command stopped while the person was away: the turn finished what it
/// could, and its question waits in Check in with no expiry. Allow starts
/// a follow-up in the same chat, on the same lead and native session, that
/// runs it and finishes; Deny closes the question. Only for the chat's
/// latest turn, unreviewed work, and the chat's owner.
async fn decide(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    axum::extract::Path(id): axum::extract::Path<Uuid>,
    Json(decision): Json<Decision>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let found = sqlx::query_as::<_, (Uuid, Uuid, String, Option<String>, String, Option<String>)>(
        "SELECT c.project_id,c.id,r.kind,r.workload,q.fields#>>'{0,question}',q.fields#>>'{0,command}'
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         JOIN LATERAL (SELECT q.fields FROM run_questions q WHERE q.run_id=r.id AND q.status='expired'
             AND q.fields#>>'{0,header}'='Command'
             AND starts_with(q.fields#>>'{0,question}',rtrim(r.question,'…'))
             ORDER BY q.created_at DESC LIMIT 1) q ON true
         WHERE r.id=$1 AND c.owner_login=$2 AND r.status='blocked' AND r.delivery IS NULL
           AND r.question IS NOT NULL AND NOT r.question_set_aside
           AND NOT EXISTS(SELECT FROM runs l WHERE l.conversation_id=c.id AND l.created_at>r.created_at)
         FOR UPDATE OF r",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((project, conversation, kind, workload, question, command)) = found else {
        return Err(crate::conflict("This command is no longer waiting."));
    };
    sqlx::query("UPDATE runs SET question_set_aside=true WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    if decision.allow && decision.always {
        let command = command.ok_or_else(|| bad("This command can only be allowed once."))?;
        allow_always(&mut *tx, id, &command).await?;
    }
    let receipt = if decision.allow {
        let prompt = late(&question);
        let selection =
            crate::models::Selection::continuing(workload.unwrap_or_else(|| "medium".into()), id);
        let turn = crate::api::Turn::follow_up(conversation, kind, prompt, selection);
        crate::api::enqueue(&app, &mut tx, project, &login, turn, Uuid::new_v4())
            .await?
            .0
    } else {
        json!({"ok": true})
    };
    tx.commit().await?;
    app.changed_in(What::project(project).on(About::Queue));
    Ok(Json(receipt))
}

async fn show(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let mode = server_default(&app.db).await?;
    Ok(Json(json!({"mode": mode})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    /// Null goes back to the suggested mode.
    #[serde(deserialize_with = "Option::deserialize")]
    mode: Option<String>,
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(choice): Json<Choice>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let chosen = choice
        .mode
        .as_deref()
        .map(|m| Mode::parse(m).ok_or_else(|| bad("Choose Approve for me or Full access.")))
        .transpose()?;
    sqlx::query("UPDATE command_settings SET mode=$1")
        .bind(chosen.map(Mode::as_str))
        .execute(&app.db)
        .await?;
    app.changed_in(What::about(About::Settings));
    Ok(Json(json!({"mode": chosen.unwrap_or_default()})))
}

/// A project's choice from an edit: absent or null follows the global default.
pub fn project_choice(value: &Value) -> crate::Api<Option<&'static str>> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) => Mode::parse(s)
            .map(|m| Some(m.as_str()))
            .ok_or_else(|| bad("Choose Approve for me, Full access or the global default.")),
        _ => Err(bad(
            "Choose Approve for me, Full access or the global default.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yolo_wins_then_the_project_then_the_server() {
        let full = |source| Access {
            mode: Mode::Full,
            source,
        };
        assert_eq!(
            resolve(Some(Mode::Approve), Mode::Approve, true),
            full(Source::Yolo)
        );
        assert_eq!(resolve(None, Mode::Approve, true), full(Source::Yolo));
        assert_eq!(
            resolve(Some(Mode::Full), Mode::Approve, false),
            full(Source::Project)
        );
        assert_eq!(resolve(None, Mode::Full, false), full(Source::Server));
        assert_eq!(resolve(None, Mode::Approve, false).mode, Mode::Approve);
        assert_eq!(Mode::default(), Mode::Approve);
        assert_eq!(
            json!(full(Source::Yolo)),
            json!({"mode":"full","source":"yolo"})
        );
    }

    #[test]
    fn guidance_differs_by_mode_only_and_never_mentions_a_kind() {
        assert_ne!(guidance(Mode::Approve), guidance(Mode::Full));
        for mode in [Mode::Approve, Mode::Full] {
            let line = guidance(mode);
            assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
            assert!(!line.contains("Ask") && !line.contains("Build"));
        }
    }
}
