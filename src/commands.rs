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

/// Claim a late Allow for the exact command, in the turn it resumed.
pub(crate) async fn allowed_later(
    job: &crate::runner::Job,
    command: &str,
) -> sqlx::Result<Option<bool>> {
    use sha2::{Digest, Sha256};
    let Some(inbox) = &job.inbox else {
        return Ok(None);
    };
    sqlx::query_scalar(
        "UPDATE run_questions q SET late_run=NULL
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE q.late_run=$1 AND r.id=$1 AND r.status='running' AND NOT r.cancel_requested
           AND c.owner_login=$4 AND c.id=q.conversation_id AND m.grant_id=q.grant_id
           AND (q.run_id<>r.id OR q.stage IS NOT DISTINCT FROM r.delivery->>'stage')
           AND (q.command_key=$2 OR (q.command_key IS NULL AND q.fields#>>'{0,command}'=$3))
         RETURNING q.late_allow",
    )
    .bind(inbox.run)
    .bind(Sha256::digest(command).to_vec())
    .bind(command)
    .bind(&inbox.login)
    .fetch_optional(&inbox.app.db)
    .await
}

pub(crate) async fn late_notice(db: &sqlx::PgPool, run: Uuid) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT (CASE WHEN late_allow THEN 'The person allowed this command in Check in: '
                     ELSE 'The person denied this command in Check in: ' END)
                 || (fields#>>'{0,question}') ||
                 CASE WHEN late_allow THEN E'\nRun it now and finish the task.' ELSE E'\nSkip it and continue.' END
         FROM run_questions q JOIN runs r ON r.id=q.late_run
         WHERE q.late_run=$1 AND (q.run_id<>r.id OR q.stage IS NOT DISTINCT FROM r.delivery->>'stage')
         ORDER BY q.created_at DESC LIMIT 1",
    )
    .bind(run)
    .fetch_optional(db)
    .await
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
/// runs it and finishes; Deny closes the question. Only for the chat's owner.
async fn decide(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    axum::extract::Path(id): axum::extract::Path<Uuid>,
    Json(decision): Json<Decision>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let found = sqlx::query_as::<_, (Uuid, Uuid, Option<String>, Uuid, bool)>(
        "SELECT c.project_id,c.id,q.fields#>>'{0,command}',q.id,r.conducted
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         JOIN LATERAL (SELECT q.id,q.fields FROM run_questions q WHERE q.run_id=r.id AND q.status='expired'
             AND q.grant_id=m.grant_id AND q.submitted_at IS NULL
             AND q.fields#>>'{0,header}'='Command'
             AND starts_with(q.fields#>>'{0,question}',rtrim(r.question,'…'))
             ORDER BY q.created_at DESC LIMIT 1) q ON true
         WHERE r.id=$1 AND c.owner_login=$2 AND r.status='blocked' AND NOT r.cancel_requested
           AND r.question IS NOT NULL AND NOT r.question_set_aside
         FOR UPDATE OF r",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((project, conversation, command, asked, conducted)) = found else {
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
    let resumes = conducted || decision.allow;
    sqlx::query("UPDATE run_questions SET late_pending=$2,late_allow=$3,submitted_at=clock_timestamp() WHERE id=$1")
        .bind(asked)
        .bind(resumes)
        .bind(decision.allow)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let receipt = if resumes {
        match resume_late(&app, asked).await {
            Ok(Some(receipt)) => Some(receipt),
            Ok(None) => {
                let line = if decision.allow {
                    "Allowed, waits for the running turn."
                } else {
                    "Decision saved. Waiting for the running turn."
                };
                pending_line(&app, asked, line).await?;
                None
            }
            Err(error) => {
                record_resume_error(&app, asked, &error).await?;
                None
            }
        }
    } else {
        Some(json!({"ok": true}))
    };
    crate::scheduler::wake();
    app.changed_in(What::project(project).on(About::Queue));
    Ok(Json(receipt.unwrap_or_else(
        || json!({"id": id, "conversation_id": conversation, "ok": true}),
    )))
}

/// Resume accepted decisions once the chat can take their turn.
pub(crate) async fn resume_commands(app: &App) -> sqlx::Result<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT q.id FROM run_questions q JOIN runs r ON r.id=q.run_id
           WHERE q.late_pending AND r.status='blocked' AND NOT r.cancel_requested
           AND NOT EXISTS(SELECT FROM runs a WHERE a.conversation_id=q.conversation_id
                          AND a.status IN ('queued','running')) ORDER BY q.created_at,q.id",
    )
    .fetch_all(&app.db)
    .await?;
    for id in ids {
        if let Err(error) = resume_late(app, id).await {
            record_resume_error(app, id, &error).await?;
        }
    }
    Ok(())
}

async fn pending_line(app: &App, asked: Uuid, line: &str) -> sqlx::Result<()> {
    let owner: Option<String> = sqlx::query_scalar(
        "UPDATE runs r SET progress=$2 FROM run_questions q,conversations c
         WHERE q.id=$1 AND q.late_pending AND r.id=q.run_id AND c.id=r.conversation_id
           AND r.status='blocked' AND NOT r.cancel_requested AND r.progress<>$2
         RETURNING c.owner_login",
    )
    .bind(asked)
    .bind(line)
    .fetch_optional(&app.db)
    .await?;
    if let Some(owner) = owner {
        app.private_changed_in(
            &owner,
            crate::changes::What::about(crate::changes::About::Work),
        );
    }
    Ok(())
}

async fn record_resume_error(app: &App, asked: Uuid, error: &crate::ApiError) -> sqlx::Result<()> {
    let reason = crate::vault::scrub::scrub(&error.1);
    let reason: String = crate::labels::single_line(&reason)
        .chars()
        .take(200)
        .collect();
    pending_line(
        app,
        asked,
        &format!("Could not resume the command. {reason}"),
    )
    .await
}

async fn resume_late(app: &App, asked: Uuid) -> crate::Api<Option<Value>> {
    let mut tx = app.db.begin().await?;
    let found = sqlx::query_as::<_, (Uuid, Uuid, Uuid, String, String, Option<String>, String, bool)>(
        "SELECT r.id,c.id,c.project_id,c.owner_login,r.kind,r.workload,q.fields#>>'{0,question}',r.conducted
         FROM run_questions q JOIN runs r ON r.id=q.run_id JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login AND m.grant_id=q.grant_id
         WHERE q.id=$1 AND q.late_pending AND r.status='blocked' AND NOT r.cancel_requested
           AND NOT EXISTS(SELECT FROM runs a WHERE a.conversation_id=c.id AND a.status IN ('queued','running'))
         FOR UPDATE OF q,r SKIP LOCKED",
    )
    .bind(asked)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, conversation, project, login, kind, workload, question, conducted)) = found
    else {
        return Ok(None);
    };
    let (target, receipt) = if conducted {
        sqlx::query("UPDATE runs SET question=NULL,question_set_aside=false WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        crate::delivery::manage::resume_command(&mut tx, id).await?;
        crate::delivery::manage::go_on(&mut tx, id).await?;
        (
            id,
            json!({"id": id, "conversation_id": conversation, "ok": true}),
        )
    } else {
        let selection =
            crate::models::Selection::continuing(workload.unwrap_or_else(|| "medium".into()), id);
        let turn = crate::api::Turn::follow_up(conversation, kind, late(&question), selection);
        let follow = Uuid::new_v4();
        let receipt = crate::api::enqueue(app, &mut tx, project, &login, turn, follow)
            .await?
            .0;
        sqlx::query("UPDATE runs SET progress='Command decision sent.' WHERE id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        (follow, receipt)
    };
    sqlx::query("UPDATE run_questions SET late_run=$2,late_pending=false WHERE id=$1")
        .bind(asked)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.changed_in(What::project(project).on(About::Queue));
    Ok(Some(receipt))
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

    #[tokio::test]
    async fn a_read_only_step_holds_and_consumes_one_late_command() -> anyhow::Result<()> {
        let Some(cluster) = crate::test_db::Cluster::start() else {
            eprintln!("PostgreSQL unavailable");
            return Ok(());
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await?;
        sqlx::raw_sql(
            r#"INSERT INTO projects(path,name,mode,dev,verify)
                VALUES('/home/example/checkout','Example','small','Local','true');
             INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
             INSERT INTO operators(login) VALUES('example-owner');
             INSERT INTO members(project_id,login,role) SELECT id,'example-owner','admin' FROM projects;
             INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'example-owner','Example','DEV' FROM projects;
             INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,provider,delivery)
                SELECT id,'sprint','Example','Local','true','running','codex',
                    '{"stage":"review","reviewer":{"provider":"codex"},"rounds":[],"decisions":"","workload":"medium"}' FROM conversations;"#,
        )
        .execute(&db)
        .await?;
        let (run, chat, grant) = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
            "SELECT r.id,c.id,m.grant_id FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login",
        )
        .fetch_one(&db)
        .await?;
        let app = crate::test_db::app(db.clone());
        let example = std::path::Path::new("example");
        let mut job = crate::runner::Job::bare(
            (example, example),
            "review",
            &crate::models::Lead {
                provider: "codex".into(),
                model: None,
                effort: None,
            },
            String::new(),
        );
        job.inbox = Some(crate::steering::Inbox {
            app: app.clone(),
            run,
            signal: app.input.listen(run),
            login: "example-owner".into(),
            questions: Some(crate::held::Grant::new(grant, chat, "DEV".into())),
            rules: None,
            spoke: Default::default(),
            opening: Default::default(),
            place: Default::default(),
        });
        job.inbox.as_ref().unwrap().open(true).await?;
        let command = "printf example";
        let question = "Run the example command?";
        let pending = crate::held::open(
            &job,
            "example-session",
            "example-request",
            vec![crate::held::Field {
                header: crate::held::COMMAND.into(),
                question: question.into(),
                options: vec![crate::held::Choice {
                    label: "Allow".into(),
                    description: "Run it.".into(),
                }],
                multiple: false,
                custom: false,
                min: 1,
                max: 1,
                command: None,
            }],
            command,
        )
        .await?;
        assert!(pending.is_some());
        drop(pending);
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT commands_open AND NOT input_open FROM runs WHERE id=$1",
            )
            .bind(run)
            .fetch_one(&db)
            .await?
        );
        sqlx::query("UPDATE run_questions SET status='expired',closed_at=now() WHERE run_id=$1")
            .bind(run)
            .execute(&db)
            .await?;
        sqlx::query("UPDATE runs SET status='blocked',question=$2 WHERE id=$1")
            .bind(run)
            .bind(question)
            .execute(&db)
            .await?;
        let active: Uuid = sqlx::query_scalar(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,provider)
             VALUES($1,'ask','Example','Local','true','running','codex') RETURNING id",
        )
        .bind(chat)
        .fetch_one(&db)
        .await?;
        let receipt = decide(
            State(app.clone()),
            Extension(Operator("example-owner".into())),
            axum::extract::Path(run),
            Json(Decision {
                allow: true,
                always: false,
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(receipt["id"], json!(run));
        assert_eq!(allowed_later(&job, command).await?, None);
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT late_pending AND late_run IS NULL FROM run_questions WHERE run_id=$1",
            )
            .bind(run)
            .fetch_one(&db)
            .await?
        );
        sqlx::query("UPDATE runs SET status='complete' WHERE id=$1")
            .bind(active)
            .execute(&db)
            .await?;
        resume_commands(&app).await?;
        sqlx::query("UPDATE runs SET status='running' WHERE id=$1")
            .bind(run)
            .execute(&db)
            .await?;
        assert_eq!(allowed_later(&job, "printf other-example").await?, None);
        assert_eq!(allowed_later(&job, command).await?, Some(true));
        assert_eq!(allowed_later(&job, command).await?, None);
        Ok(())
    }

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
