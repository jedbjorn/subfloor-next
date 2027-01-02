//! What the work on a release left behind goes once it is published. Warm
//! builds are for the time between releases. In use, uncommitted, or not made
//! by this app: it stays.
use super::worker::Work;
use crate::{App, connections, environments, runner::keep, runner::kept, server_update, worktrees};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use uuid::Uuid;

/// How long the session files of finished steps stay.
const SESSIONS: Duration = Duration::from_secs(14 * 86_400);

/// One line in the release's log says what went and what could not. Nothing
/// here changes the release.
pub(super) async fn run(work: Work) {
    let (app, project) = (&work.app, work.row.project_id);
    let boxes = environments::boxes::clear(app, project).await;
    let silent = boxes.as_ref().map_or_else(|_| vec![], |b| b.1.clone());
    let parts = [
        ("worktrees", worktrees::trim(app, Some(project), 0).await),
        ("checks and jobs", kept::trim(Some(project), 0).await),
        ("the project's checkout", checkout(&work.row.path).await),
        ("test boxes", boxes.map(|b| b.0).map_err(Into::into)),
        ("old update copies", updates(app).await),
        ("session files", sessions(app, project).await),
    ];
    work.log(&line(&parts, &silent));
    app.changed_in(crate::changes::What::project(project).on(crate::changes::About::Releases));
}

fn line(parts: &[(&str, Result<u64>)], silent: &[String]) -> String {
    let megabytes = |bytes: u64| format!("{} MB", bytes.div_ceil(1_000_000));
    let gone: Vec<_> = parts
        .iter()
        .filter_map(|(name, freed)| Some((name, *freed.as_ref().ok().filter(|b| **b > 0)?)))
        .collect();
    let mut line = format!(
        "\nCleaned up after the release: {} freed",
        megabytes(gone.iter().map(|g| g.1).sum())
    );
    if !gone.is_empty() {
        let each: Vec<_> = gone
            .iter()
            .map(|(name, bytes)| format!("{name} {}", megabytes(*bytes)))
            .collect();
        line += &format!(" ({})", each.join(", "));
    }
    line += ".";
    for (name, freed) in parts {
        if let Err(error) = freed {
            line += &format!(" Not cleaned: {name}, {error:#}.");
        }
    }
    if !silent.is_empty() {
        line += &format!(" No answer from {}.", silent.join(", "));
    }
    line + "\n"
}

async fn updates(app: &App) -> Result<u64> {
    let app = app.clone();
    Ok(tokio::task::spawn_blocking(move || server_update::tidy(&app)).await??)
}

/// Only Cargo's build folders. A server built in this checkout runs from one,
/// and its launcher starts it from there again: then all of them stay.
async fn checkout(path: &str) -> Result<u64> {
    let path = fs::canonicalize(path)?;
    if std::env::current_exe()?.starts_with(&path) {
        return Ok(0);
    }
    let mut freed = 0;
    for dir in kept::built(&path).await? {
        if worktrees::in_use(dir.clone()).await?.is_some() {
            continue;
        }
        let bytes = kept::size(&dir);
        keep::clear(&dir).await?;
        freed += bytes;
    }
    Ok(freed)
}

/// Steps of work that ended well, by the session IDs this app recorded. A
/// session that a chat, unfinished work or a recent step also names stays,
/// and so does the one a chat goes on in after a step (`history::latest`).
const ENDED: &str = "SELECT DISTINCT c.owner_login,x.id FROM runs s
    JOIN runs t ON t.id=s.parent_run JOIN conversations c ON c.id=t.conversation_id
    CROSS JOIN LATERAL (VALUES (s.session_id),(s.live_session)) x(id)
    WHERE c.project_id=$1 AND x.id IS NOT NULL
      AND t.status IN ('verified','complete') AND t.finished_at<now()-$2*interval '1 second'
      AND (s.step NOT IN ('develop','unit','repair') OR t.session_id IS NOT NULL
        OR EXISTS(SELECT FROM runs u WHERE u.parent_run=t.id AND u.step='unit' AND u.session_id IS NOT NULL))
      AND NOT EXISTS(SELECT FROM runs o LEFT JOIN runs p ON p.id=o.parent_run
        WHERE x.id IN (o.session_id,o.live_session) AND (p.id IS NULL
          OR p.status NOT IN ('verified','complete') OR p.finished_at>=now()-$2*interval '1 second'))
      AND NOT EXISTS(SELECT FROM work_items w JOIN runs o ON o.id=w.run_id
        WHERE w.session_id=x.id AND o.status NOT IN ('verified','complete'))";

async fn sessions(app: &App, project: Uuid) -> Result<u64> {
    let ended: Vec<(String, Uuid)> = sqlx::query_as(ENDED)
        .bind(project)
        .bind(SESSIONS.as_secs_f64())
        .fetch_all(&app.db)
        .await?;
    let mut people: HashMap<String, HashSet<Uuid>> = HashMap::new();
    for (login, id) in ended {
        people.entry(login).or_default().insert(id);
    }
    let mut freed = 0;
    for (login, ids) in people {
        // Someone who left has no profile any more.
        let Ok(profile) = connections::profile_path(&app.db, &app.cfg, &login).await else {
            continue;
        };
        let (claude, codex) = (
            home("CLAUDE_CONFIG_DIR", ".claude", profile.as_deref()),
            home("CODEX_HOME", ".codex", profile.as_deref()),
        );
        freed += tokio::task::spawn_blocking(move || {
            let before = SystemTime::now() - SESSIONS;
            let claude = claude.map_or(0, |dir| remove_claude(&dir, &ids, before));
            claude + codex.map_or(0, |dir| remove_codex(&dir, &ids, before))
        })
        .await?;
    }
    Ok(freed)
}

/// Where a provider's CLI keeps its data, as `process::provider` tells it.
fn home(variable: &str, folder: &str, profile: Option<&Path>) -> Option<PathBuf> {
    if let Some(home) = profile {
        return Some(home.join(folder));
    }
    let own = std::env::var_os(variable).map(PathBuf::from);
    own.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(folder)))
}

fn inside(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|entry| entry.path()).collect()
}

/// A file of these sessions that nobody wrote to since. Its bytes when it went.
fn remove(file: &Path, before: SystemTime) -> Option<u64> {
    let meta = fs::symlink_metadata(file).ok()?;
    if !meta.is_file() || meta.modified().ok()? >= before {
        return None;
    }
    fs::remove_file(file).ok().map(|()| meta.len())
}

/// `projects/<folder>/<session>.jsonl`, with the session's helpers in a
/// folder of the same name.
fn remove_claude(dir: &Path, ids: &HashSet<Uuid>, before: SystemTime) -> u64 {
    let mut freed = 0;
    for project in inside(&dir.join("projects")) {
        for id in ids {
            let Some(bytes) = remove(&project.join(format!("{id}.jsonl")), before) else {
                continue;
            };
            let helpers = project.join(id.to_string());
            freed += bytes + kept::size(&helpers);
            let _ = fs::remove_dir_all(helpers);
            // Goes only when nothing else is in it.
            let _ = fs::remove_dir(&project);
        }
    }
    freed
}

/// `sessions/<year>/<month>/<day>/rollout-<time>-<session>.jsonl`.
fn remove_codex(dir: &Path, ids: &HashSet<Uuid>, before: SystemTime) -> u64 {
    let days = inside(&dir.join("sessions"))
        .into_iter()
        .flat_map(|year| inside(&year))
        .flat_map(|month| inside(&month));
    days.flat_map(|day| inside(&day))
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str()?.strip_suffix(".jsonl"))
                .and_then(|name| name.get(name.len().checked_sub(36)?..))
                .and_then(|id| Uuid::parse_str(id).ok())
                .is_some_and(|id| ids.contains(&id))
        })
        .filter_map(|file| remove(&file, before))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_files_of_these_sessions_go() {
        let home = tempfile::tempdir().unwrap();
        let [old, recent, other] = std::array::from_fn(|_| Uuid::new_v4());
        let before = SystemTime::now() - SESSIONS;
        let write = |path: String, days: u32| {
            let path = home.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "session").unwrap();
            let at = SystemTime::now() - Duration::from_secs(86_400) * days;
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(at).unwrap();
            path
        };
        let day = "sessions/2026/12/01/rollout-2026-12-01T00-10-09";
        let gone = [
            write(format!("projects/step/{old}.jsonl"), 20),
            write(format!("projects/step/{old}/subagents/one.jsonl"), 20),
            write(format!("{day}-{old}.jsonl"), 20),
        ];
        let stays = [
            write(format!("projects/shared/{recent}.jsonl"), 3),
            write(format!("projects/shared/{other}.jsonl"), 20),
            write(format!("{day}-{recent}.jsonl"), 3),
            write(format!("{day}-{other}.jsonl"), 20),
        ];
        let ids = HashSet::from([old, recent]);
        assert!(remove_claude(home.path(), &ids, before) > 0);
        assert!(remove_codex(home.path(), &ids, before) > 0);
        assert!(gone.iter().all(|path| !path.exists()));
        assert!(!home.path().join("projects/step").exists());
        assert!(stays.iter().all(|path| path.exists()));
    }

    /// A step's own session ends with it. One that a chat goes on in, or that
    /// unfinished or recent work names, does not.
    #[tokio::test]
    async fn a_session_someone_can_still_continue_stays() {
        let Some(cluster) = crate::test_db::Cluster::start() else {
            eprintln!("test skipped: PostgreSQL server tools are not installed");
            return;
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await.unwrap();
        let (project, chat): (Uuid, Uuid) = sqlx::query_as(
            "WITH o AS (INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING),
                p AS (INSERT INTO projects(path,name,mode,dev,verify) VALUES('/p','p','small','Local','') RETURNING id,machine_id),
                e AS (INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM p)
             INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'local','x','DEV' FROM p
             RETURNING project_id,id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let work = async |status: &str, days: i32, session: Option<Uuid>| -> Uuid {
            sqlx::query_scalar(
                "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,delivery,status,session_id,created_at,finished_at)
                 VALUES($1,'build','x','true','true','{}',$2,$3,now()-$4*interval '1 day',now()-$4*interval '1 day') RETURNING id",
            )
            .bind(chat)
            .bind(status)
            .bind(session)
            .bind(days)
            .fetch_one(&db)
            .await
            .unwrap()
        };
        let step = async |of: Uuid, step: &str, session: Uuid| {
            sqlx::query(
                "INSERT INTO runs(kind,prompt,dev,verify,parent_run,step,status,session_id)
                 VALUES('step','x','','',$1,$2,'complete',$3)",
            )
            .bind(of)
            .bind(step)
            .bind(session)
            .execute(&db)
            .await
            .unwrap();
            session
        };
        let id = Uuid::new_v4;
        // DEV's session is the one the chat goes on in.
        let dev = id();
        let done = work("verified", 20, Some(dev)).await;
        step(done, "develop", dev).await;
        let review = step(done, "review", id()).await;
        // Without a session of its own the chat takes DEV's from the step.
        let bare = work("verified", 20, None).await;
        step(bare, "develop", id()).await;
        // Not with units: each saw only its part.
        let units = work("verified", 20, None).await;
        let unit = step(units, "unit", id()).await;
        for (status, days) in [("blocked", 20), ("cancelled", 20), ("verified", 3)] {
            let other = work(status, days, None).await;
            step(other, "review", id()).await;
            // Named by ended work too, but this one still needs it.
            let shared = step(other, "review", id()).await;
            step(done, "review", shared).await;
        }
        let ended: Vec<(String, Uuid)> = sqlx::query_as(ENDED)
            .bind(project)
            .bind(SESSIONS.as_secs_f64())
            .fetch_all(&db)
            .await
            .unwrap();
        let ended: HashSet<Uuid> = ended.into_iter().map(|(_, id)| id).collect();
        assert_eq!(ended, HashSet::from([review, unit]));
    }

    #[test]
    fn one_line_says_what_went_and_what_did_not() {
        let parts = [
            ("worktrees", Ok(2_000_000)),
            ("checks and jobs", Ok(0)),
            ("session files", Err(anyhow::anyhow!("no database"))),
        ];
        assert_eq!(
            line(&parts, &["Pool".into()]),
            "\nCleaned up after the release: 2 MB freed (worktrees 2 MB). Not cleaned: session files, no database. No answer from Pool.\n"
        );
    }
}
