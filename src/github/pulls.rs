//! The open pull requests of the connected repositories, for Check in. GitHub
//! is asked once for a whole repository, when somebody looks and the last
//! answer is older than a minute. What is known is shown at once, whatever
//! GitHub does meanwhile.
use super::{
    broker::{Failure, Repository},
    found, overview,
    watch::{self, secs},
};
use crate::{Api, App, auth::Operator};
use axum::{
    Json,
    extract::{Extension, Query, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::{Notify, Semaphore};
use uuid::Uuid;

/// Seconds an answer of GitHub is good for.
const FRESH: f64 = 60.0;

#[derive(Clone, Default)]
struct Known {
    /// The binding it was read under.
    revision: i64,
    reading: bool,
    /// When GitHub may be asked again.
    next: Option<Instant>,
    /// Unix milliseconds of the last answer.
    read_at: Option<i64>,
    pulls: Vec<Value>,
    total: i64,
    problem: Option<(&'static str, i64)>,
}

static KNOWN: LazyLock<Mutex<HashMap<Uuid, Known>>> = LazyLock::new(Mutex::default);
static DONE: Notify = Notify::const_new();

fn known() -> MutexGuard<'static, HashMap<Uuid, Known>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

fn unix_ms() -> i64 {
    SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| d.as_millis() as i64)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scope {
    /// Left out: every project the caller is a member of.
    project: Option<Uuid>,
    /// Answer once GitHub did, instead of with what is known.
    #[serde(default)]
    wait: bool,
}

#[derive(sqlx::FromRow)]
struct Project {
    id: Uuid,
    name: String,
    #[sqlx(json)]
    github: Value,
    revision: Option<i64>,
}

/// A pull request the host opened in one of the projects.
#[derive(sqlx::FromRow)]
struct Ours {
    project: Uuid,
    number: i32,
    head: String,
    approved: bool,
    /// Its checks as the watcher reads them, when that was for `ci_head`.
    checks: Value,
    ci_head: Option<String>,
    failed: bool,
    created: i64,
    /// The caller's own chat it belongs to.
    chat: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct Chat {
    id: Uuid,
    project: Uuid,
    title: String,
}

pub(crate) async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Query(scope): Query<Scope>,
) -> Api {
    let mut projects: Vec<Project> = sqlx::query_as(&format!(
        "SELECT p.id,p.name,{} AS github,
            (SELECT revision FROM github_projects WHERE project_id=p.id) AS revision
         FROM projects p JOIN members m ON m.project_id=p.id
         WHERE m.login=$1 AND ($2::uuid IS NULL OR p.id=$2) ORDER BY p.created_at",
        found::ROW
    ))
    .bind(&login)
    .bind(scope.project)
    .fetch_all(&app.db)
    .await?;
    if scope.project.is_some() && projects.is_empty() {
        return Err(crate::missing());
    }
    let ids: Vec<Uuid> = projects.iter().map(|p| p.id).collect();
    for p in &mut projects {
        found::explain(p.id, &mut p.github, true);
        refresh(&app, p);
    }
    if scope.wait {
        let done = settled(&ids);
        let _ = tokio::time::timeout(Duration::from_secs(25), done).await;
    }

    let ours: Vec<Ours> = sqlx::query_as(
        "SELECT p.project_id AS project,p.number,p.head_sha AS head,p.failure_class IS NOT NULL AS failed,
            coalesce(p.approved_tree=p.pushed_tree,false) AS approved,
            p.ci_checks||jsonb_build_object('state',p.ci_state) AS checks,p.ci_head,
            run_ms(p.created_at) AS created,CASE WHEN c.owner_login=$2 THEN c.id END AS chat
         FROM pull_requests p JOIN runs r ON r.id=p.run_id JOIN conversations c ON c.id=r.conversation_id
         JOIN github_projects g ON g.project_id=p.project_id AND lower(g.repository)=lower(p.repository)
         WHERE p.project_id=ANY($1) AND p.state='open' ORDER BY p.created_at DESC",
    )
    .bind(&ids)
    .bind(&login)
    .fetch_all(&app.db)
    .await?;
    let chats: Vec<Chat> = sqlx::query_as(
        "SELECT id,project_id AS project,title FROM conversations
         WHERE owner_login=$1 AND project_id=ANY($2) AND role<>'OPS'
         ORDER BY updated_at DESC LIMIT 500",
    )
    .bind(&login)
    .bind(&ids)
    .fetch_all(&app.db)
    .await?;
    let chat_ids: Vec<Uuid> = chats.iter().map(|c| c.id).collect();
    let git = overview::chats(&app, &login, &chat_ids).await?;

    let mut out = Vec::new();
    for p in projects {
        let state = known()
            .get(&p.id)
            .filter(|k| Some(k.revision) == p.revision)
            .cloned()
            .unwrap_or_default();
        let connected = p.github["repository"] != "";
        let work: Vec<Value> = chats
            .iter()
            .filter(|c| connected && c.project == p.id)
            .filter_map(|c| {
                let work = git.get(&c.id)?.work.as_ref()?;
                (work.stands == "approved")
                    .then(|| json!({"conversation_id": c.id, "run": work.run, "title": c.title}))
            })
            .collect();
        let mine: Vec<&Ours> = ours.iter().filter(|o| o.project == p.id).collect();
        let (pulls, gone) = if connected {
            together(&p, &state, &mine, &git)
        } else {
            Default::default()
        };
        if !gone.is_empty() {
            // Merged or closed on GitHub since the watcher read them.
            let name = p.github["repository"].as_str().unwrap_or_default();
            let mut db = app.db.acquire().await?;
            if watch::hint(&mut db, name, &gone, &[]).await? > 0 {
                watch::wake();
            }
        }
        out.push(json!({
            "id": p.id, "name": p.name, "github": p.github, "work": work,
            "more": (state.total - state.pulls.len() as i64).max(0),
            "pulls": pulls, "read_at": state.read_at, "reading": state.reading,
            "problem": state.problem.map(|(kind, since)| json!({"kind": kind, "since": since})),
        }));
    }
    Ok(Json(json!({ "projects": out })))
}

/// GitHub's list with what the host knows of its own pull requests, and the
/// numbers of those that are not open any more.
fn together(
    project: &Project,
    state: &Known,
    ours: &[&Ours],
    git: &HashMap<Uuid, overview::Git>,
) -> (Vec<Value>, Vec<i32>) {
    let mut gone = Vec::new();
    let mut pulls = Vec::new();
    for own in ours {
        let listed = state.pulls.iter().any(|p| p["number"] == own.number);
        // All of them were read after this one was opened, and it is not there.
        let whole = state.total == state.pulls.len() as i64;
        if !listed && whole && state.read_at.is_some_and(|at| at > own.created) {
            gone.push(own.number);
        } else if !listed && let Some(chat) = own.chat {
            // Known here before GitHub's list has it.
            let known = git.get(&chat).into_iter().flat_map(|g| &g.pulls);
            let view = known
                .filter(|v| v["state"] == "open")
                .find(|v| v["number"] == own.number);
            pulls.extend(view.map(|view| {
                let mut view = view.clone();
                view["conversation_id"] = json!(chat);
                view
            }));
        }
    }
    for row in &state.pulls {
        let mut view = row.clone();
        let head = view
            .as_object_mut()
            .and_then(|v| v.remove("head"))
            .unwrap_or_default();
        if let Some(own) = ours.iter().find(|o| view["number"] == o.number) {
            // The host's own review counts, not one on GitHub.
            view["reviewed"] = json!(own.approved);
            view["head_moved"] = json!(head != own.head.as_str());
            if !own.failed && own.ci_head.as_deref().is_some_and(|at| head == at) {
                view["checks"] = own.checks.clone();
            }
            view["conversation_id"] = json!(own.chat);
        }
        pulls.push(view);
    }
    let name = project.github["repository"].as_str().unwrap_or_default();
    for view in &mut pulls {
        view["url"] = json!(format!("https://github.com/{name}/pull/{}", view["number"]));
        if let Some((kind, since)) = state.problem {
            view["problem"] = json!({"kind": kind, "since": since});
        }
    }
    (pulls, gone)
}

/// Ask GitHub in the background when what is known is old.
fn refresh(app: &App, project: &Project) {
    let name = project.github["repository"].as_str().unwrap_or_default();
    let (Some(revision), false) = (project.revision, name.is_empty()) else {
        return;
    };
    let mut all = known();
    let entry = all.entry(project.id).or_default();
    if entry.revision != revision {
        *entry = Known {
            revision,
            ..Known::default()
        };
    }
    if entry.reading || entry.next.is_some_and(|at| at > Instant::now()) {
        return;
    }
    entry.reading = true;
    drop(all);
    let (app, id, name) = (app.clone(), project.id, name.to_owned());
    tokio::spawn(async move {
        static SLOTS: Semaphore = Semaphore::const_new(3);
        let slot = SLOTS.acquire().await;
        let repo = Repository {
            db: &app.db,
            project: id,
            revision,
            name: &name,
        };
        let read = repo.open_pulls().await;
        drop(slot);
        if let Some(entry) = known().get_mut(&id).filter(|k| k.revision == revision) {
            entry.take(read);
        }
        DONE.notify_waiters();
    });
}

impl Known {
    fn take(&mut self, read: Result<(Vec<Value>, i64), Failure>) {
        let now = unix_ms();
        let mut wait = Duration::from_secs_f64(secs(FRESH));
        self.reading = false;
        let kind = match read {
            Ok((rows, total)) => {
                self.pulls = rows.iter().filter_map(view).collect();
                self.total = total;
                self.read_at = Some(now);
                self.problem = None;
                self.next = Some(Instant::now() + wait);
                return;
            }
            Err(Failure::RateLimited(until)) => {
                let left = until.map_or(0, |at| at - now / 1000).max(0);
                wait = wait.max(Duration::from_secs(left as u64));
                "rate_limited"
            }
            Err(Failure::Unreachable) => "unreachable",
            Err(Failure::AccessLost) => "access_lost",
        };
        let since = self.problem.filter(|p| p.0 == kind).map_or(now, |p| p.1);
        self.problem = Some((kind, since));
        self.next = Some(Instant::now() + wait);
    }
}

/// Wait until none of these is being read.
async fn settled(ids: &[Uuid]) {
    loop {
        let done = DONE.notified();
        tokio::pin!(done);
        done.as_mut().enable();
        let reading = {
            let all = known();
            ids.iter().any(|id| all.get(id).is_some_and(|k| k.reading))
        };
        if !reading {
            return;
        }
        done.await;
    }
}

/// One row of GitHub's list as `overview` shows a pull request, with its head
/// to compare. An approval is for the commit it was given for.
fn view(row: &Value) -> Option<Value> {
    let number = row["number"].as_i64().filter(|n| *n > 0)?;
    let title: String = row["title"].as_str()?.chars().take(256).collect();
    let head = row["headRefOid"].as_str()?;
    let reviews = row["latestOpinionatedReviews"]["nodes"].as_array();
    let given = |state: &str| {
        reviews
            .into_iter()
            .flatten()
            .filter(|r| r["state"] == state)
            .map(|r| r["commit"]["oid"].as_str())
            .collect::<Vec<_>>()
    };
    let approvals = given("APPROVED");
    let reviewed = !approvals.is_empty() && given("CHANGES_REQUESTED").is_empty();
    Some(json!({
        "number": number, "title": title, "state": "open", "draft": row["isDraft"] == true,
        "author": row["author"]["login"].as_str(),
        "reviewed": reviewed, "head_moved": reviewed && !approvals.contains(&Some(head)), "head": head,
        "checks": {"total": 0, "done": 0, "failing": [], "state": match &row["statusCheckRollup"] {
            Value::Null => "none",
            checks => match checks["state"].as_str() {
                Some("SUCCESS") => "green",
                Some("FAILURE" | "ERROR") => "red",
                _ => "pending",
            },
        }},
        "mergeable": match row["mergeStateStatus"].as_str() {
            Some("DIRTY") => Some("dirty"),
            Some("BEHIND") => Some("behind"),
            Some("BLOCKED") => Some("blocked"),
            Some("CLEAN" | "HAS_HOOKS") => Some("clean"),
            _ => None,
        },
        "problem": null,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_is_for_the_commit_it_was_given_for() {
        let row = |reviews: Value| {
            view(
                &json!({"number": 7, "title": "Bump left-pad", "isDraft": false, "headRefOid": "b",
                "mergeStateStatus": "CLEAN", "author": {"login": "dependabot"},
                "statusCheckRollup": {"state": "SUCCESS"},
                "latestOpinionatedReviews": {"nodes": reviews}}),
            )
            .unwrap()
        };
        let review = |state: &str, at: &str| json!({"state": state, "commit": {"oid": at}});
        let facts = |v: Value| (v["reviewed"] == true, v["head_moved"] == true);
        assert_eq!(facts(row(json!([]))), (false, false));
        assert_eq!(facts(row(json!([review("APPROVED", "b")]))), (true, false));
        assert_eq!(facts(row(json!([review("APPROVED", "a")]))), (true, true));
        let mixed = json!([review("APPROVED", "b"), review("CHANGES_REQUESTED", "a")]);
        assert_eq!(facts(row(mixed)), (false, false));
        let one = row(Value::Null);
        assert_eq!(one["checks"]["state"], "green");
        assert_eq!(one["mergeable"], "clean");
        assert!(view(&json!({"number": 0, "title": "x", "headRefOid": "b"})).is_none());
    }

    #[test]
    fn a_failed_read_keeps_the_list_and_says_since_when() {
        let mut known = Known::default();
        known.take(Ok((
            vec![json!({"number": 7, "title": "x", "headRefOid": "b"})],
            3,
        )));
        assert_eq!((known.pulls.len(), known.total), (1, 3));
        known.take(Err(Failure::Unreachable));
        let since = known.problem.unwrap();
        known.take(Err(Failure::Unreachable));
        assert_eq!((known.pulls.len(), known.problem), (1, Some(since)));
        known.take(Err(Failure::RateLimited(Some(unix_ms() / 1000 + 600))));
        assert_eq!(known.problem.unwrap().0, "rate_limited");
        assert!(known.next.unwrap() > Instant::now() + Duration::from_secs(500));
        known.take(Ok((Vec::new(), 0)));
        assert!(known.problem.is_none() && known.pulls.is_empty());
    }
}
