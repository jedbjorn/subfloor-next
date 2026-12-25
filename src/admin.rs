//! Project-scoped, read-only inventory. Git registration and saved run
//! evidence are separate facts. Neither implies the current files are clean.
mod manifests;

use crate::{Api, App, api::access, auth::Operator, conflict, runner};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::get,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
};
use tokio::sync::Semaphore;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new().route("/api/projects/{id}/admin/overview", get(overview))
}

// Git can include other operators' checkouts, lock reasons, and unrelated
// worktrees. Never serialize this map. Keep only the approved fields when
// joining a record to an authorized path.
fn registry(text: &str) -> HashMap<PathBuf, Value> {
    let mut records = HashMap::new();
    for entry in text.split("\0\0") {
        let mut fields = entry.split('\0');
        let Some(path) = fields.next().and_then(|s| s.strip_prefix("worktree ")) else {
            continue;
        };
        let (mut branch, mut head) = (None, None);
        let (mut locked, mut prunable) = (false, false);
        for field in fields {
            if let Some(name) = field.strip_prefix("branch refs/heads/") {
                branch = Some(name);
            } else if let Some(hash) = field.strip_prefix("HEAD ") {
                if matches!(hash.len(), 40 | 64) && hash.bytes().all(|c| c.is_ascii_hexdigit()) {
                    head = Some(hash);
                }
            } else {
                locked |= field == "locked" || field.starts_with("locked ");
                prunable |= field == "prunable" || field.starts_with("prunable ");
            }
        }
        records.insert(
            path.into(),
            json!({
                "branch": branch, "head": head, "locked": locked, "prunable": prunable
            }),
        );
    }
    records
}

const WORKTREE_LIMIT: usize = 100;
static INSPECTIONS: Semaphore = Semaphore::const_new(2);

async fn overview(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    access(&app, id, &login, true).await?;
    let permit = Arc::new(
        INSPECTIONS
            .try_acquire()
            .map_err(|_| conflict("Project inspection is busy. Try again shortly."))?,
    );
    let (path, dev, check) = sqlx::query_as::<_, (String, String, bool)>(
        "SELECT path, dev, verify<>'' FROM projects WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    let root = FsPath::new(&path);
    if tokio::fs::canonicalize(root).await.ok().as_deref() != Some(root)
        || root.starts_with(&app.cfg.state)
        || app.cfg.state.starts_with(root)
    {
        return Err(conflict(
            "The project checkout has moved or is unavailable.",
        ));
    }

    // Match the conversation window served by /state. Only the most recent
    // editing run per conversation can supply a Review link here. Return no
    // patches, prompts, answers, commands or client-selected worktree paths.
    let mut runs = sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT c.id, jsonb_build_object(
            'id',c.id, 'title',c.title, 'run',r.id, 'kind',r.kind, 'status',r.status,
            'created_at',r.created_at, 'settings_match',r.dev=p.dev AND r.verify=p.verify
                AND r.machine_id=p.machine_id AND r.environment_revision=p.environment_revision)
         FROM (SELECT id,title FROM conversations
               WHERE project_id=$1 AND owner_login=$2 ORDER BY updated_at DESC LIMIT 500) c
         JOIN projects p ON p.id=$1
         JOIN LATERAL (
            SELECT id,kind,status,created_at,dev,verify,machine_id,environment_revision FROM runs
            WHERE conversation_id=c.id AND kind IN ('build','sprint') AND worktree<>''
            ORDER BY created_at DESC LIMIT 1
         ) r ON true
         -- One the server cleared away is no worktree any more.
         WHERE NOT EXISTS (SELECT FROM worktree_states w WHERE w.conversation_id=c.id AND w.restored_at IS NULL)
         ORDER BY r.created_at DESC LIMIT $3",
    )
    .bind(id)
    .bind(login)
    .bind((WORKTREE_LIMIT + 1) as i64)
    .fetch_all(&app.db)
    .await?;
    let more = runs.len() > WORKTREE_LIMIT;
    runs.truncate(WORKTREE_LIMIT);

    let inventory = tokio::task::spawn_blocking({
        let root = root.to_owned();
        let permit = Arc::clone(&permit);
        move || {
            let _permit = permit;
            manifests::scan(&root)
        }
    });
    let (git, files) = tokio::join!(runner::list_worktrees(root), inventory);
    let inventory = files.ok().and_then(Result::ok).ok_or_else(|| {
        conflict("Could not inspect this checkout. Check read access on the host.")
    })?;
    let git_available = git.is_ok();
    let mut registry = registry(&git.unwrap_or_default());
    let checkout = registry.remove(root);
    let worktrees = authorized_worktrees(runs, &app.cfg.state, &mut registry);
    Ok(Json(json!({
        "dev":dev, "check_configured":check,
        "checkout":checkout, "git_available":git_available,
        "worktrees":worktrees, "more_worktrees":more, "inventory":inventory,
    })))
}

fn authorized_worktrees(
    runs: Vec<(Uuid, Value)>,
    state: &FsPath,
    registry: &mut HashMap<PathBuf, Value>,
) -> Vec<Value> {
    runs.into_iter()
        .map(|(id, mut details)| {
            let path = state.join("worktrees").join(id.to_string());
            details["git"] = registry.remove(&path).unwrap_or(Value::Null);
            details["path"] = json!(path);
            details
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_registry_from_git() {
        let dir = tempfile::tempdir().unwrap();
        runner::init_repo(dir.path()).await.unwrap();
        let text = runner::list_worktrees(dir.path()).await.unwrap();
        let entries = registry(&text);
        assert_eq!(entries[dir.path()]["branch"], "main");
        assert!(entries[dir.path()]["head"].is_string());
    }

    #[test]
    fn joins_only_own_worktrees_even_with_embedded_newlines() {
        let state = FsPath::new("/test state");
        let own = Uuid::new_v4();
        let other = Uuid::new_v4();
        let missing = Uuid::new_v4();
        let hash = "a".repeat(40);
        let records = format!(
            "worktree /project\nname\0HEAD {hash}\0branch refs/heads/main\0\0\
             worktree /test state/worktrees/{own}\0HEAD {hash}\0detached\0locked private reason\0\0\
             worktree /test state/worktrees/{other}\0HEAD {hash}\0branch refs/heads/private\0\0"
        );
        let mut registry = registry(&records);
        assert_eq!(registry[FsPath::new("/project\nname")]["branch"], "main");
        let result = authorized_worktrees(
            vec![(own, json!({})), (missing, json!({}))],
            state,
            &mut registry,
        );
        assert_eq!(result[0]["git"]["head"], hash);
        assert_eq!(result[0]["git"]["locked"], true);
        assert!(result[0]["git"]["branch"].is_null());
        assert!(result[1]["git"].is_null());
        let response = json!(result).to_string();
        assert!(!response.contains("private") && !response.contains(&other.to_string()));
    }
}
