//! How much command access the coding harnesses get. Exactly two modes:
//! Approve for me (the shell is on for editing work; the harness's own
//! reviewer or sandbox stops risky commands and the host asks the person)
//! and Full access (no command approvals, no harness sandbox). A project
//! chooses one or follows the server default. In both, the credential mask
//! (runner/confine.rs), the vault and the key proxy stay, and Ask turns and
//! review steps stay read-only. The runners apply the mode per harness.
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, denied,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Project,
    Server,
    /// Work launched with the per-sprint YOLO option runs with Full access.
    Yolo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Access {
    pub mode: Mode,
    pub source: Source,
}

/// The one place the effective mode is decided: YOLO work, else the
/// project's choice, else the server default.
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

pub async fn server_default(db: &sqlx::PgPool) -> sqlx::Result<Mode> {
    let mode: Option<String> = sqlx::query_scalar("SELECT mode FROM command_settings")
        .fetch_optional(db)
        .await?;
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

/// Test seam until the per-sprint YOLO flag joins: a scratch server treats
/// the projects listed in the file `SF_TEST_YOLO` names as YOLO work. Read on
/// every launch; ignored by every other server.
pub fn test_yolo(project: Uuid) -> bool {
    std::env::var_os("SF_SCRATCH_SERVER").is_some_and(|v| v == "1")
        && std::env::var_os("SF_TEST_YOLO")
            .and_then(|file| std::fs::read_to_string(file).ok())
            .is_some_and(|ids| ids.split_whitespace().any(|id| id == project.to_string()))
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
            "Commands: Approve for me. When the task lets you edit, run the commands the work needs yourself instead of asking the person; risky ones may be stopped and the host then asks the person. Never read, print or handle credentials: walk the person through sign-ins instead.\n"
        }
        Mode::Full => {
            "Commands: Full access. When the task lets you edit, run the commands the work needs yourself, with no approvals. Never read, print or handle credentials: walk the person through sign-ins instead.\n"
        }
    }
}

// ---------- The server default (Global settings) ----------

pub fn routes() -> Router<App> {
    Router::new().route("/api/server/commands", get(show).post(set))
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
    mode: String,
}

async fn set(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(choice): Json<Choice>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let mode =
        Mode::parse(&choice.mode).ok_or_else(|| bad("Choose Approve for me or Full access."))?;
    sqlx::query("UPDATE command_settings SET mode=$1")
        .bind(mode.as_str())
        .execute(&app.db)
        .await?;
    app.changed();
    Ok(Json(json!({"mode": mode})))
}

/// A project's choice from an edit: absent or null follows the server default.
pub fn project_choice(value: &Value) -> crate::Api<Option<&'static str>> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) => Mode::parse(s)
            .map(|m| Some(m.as_str()))
            .ok_or_else(|| bad("Choose Approve for me, Full access or the server default.")),
        _ => Err(bad(
            "Choose Approve for me, Full access or the server default.",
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
