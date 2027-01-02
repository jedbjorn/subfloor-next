//! Projects connect to GitHub by themselves: when the `origin` of the
//! project's own checkout is a repository on github.com that the server's
//! sign-in may push to, the host connects it with the same defaults as a
//! person who connects by hand. Everything else stays unconnected and says why.
//!
//! It runs as the server, for the server owner's sign-in. A project that was
//! ever connected is left alone: a `github_projects` row stays after a
//! disconnect. Agents of a project's members can write the checkout's Git
//! config, so once a project is shared the remote is not read again: what it
//! said before then is what counts.
use super::{
    broker::{self, Access, Repository},
    watch::{self, secs},
};
use crate::{
    App,
    changes::What,
    loops::{On, REST, run_loop},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    path::Path,
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, Semaphore};
use uuid::Uuid;

/// Seconds between two looks at one project.
const AGAIN: f64 = 180.0;

struct Look {
    at: Instant,
    /// Asked for, and not started yet.
    due: bool,
    reason: Option<&'static str>,
}

static LOOKS: LazyLock<Mutex<HashMap<Uuid, Look>>> = LazyLock::new(Mutex::default);
static WAKE: Notify = Notify::const_new();

fn looks() -> MutexGuard<'static, HashMap<Uuid, Look>> {
    LOOKS.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn wake() {
    WAKE.notify_one();
}

/// Look at this project soon, unless that was done a moment ago.
pub(crate) fn ask(project: Uuid) {
    let mut looks = looks();
    let wait = Duration::from_secs_f64(secs(AGAIN));
    if looks
        .get(&project)
        .is_some_and(|l| l.due || l.at.elapsed() < wait)
    {
        return;
    }
    let reason = looks.get(&project).and_then(|l| l.reason);
    let at = Instant::now();
    looks.insert(
        project,
        Look {
            at,
            due: true,
            reason,
        },
    );
    drop(looks);
    wake();
}

/// How a project's row in the workspace says where it stands with GitHub:
/// the repository, whether the host found it in the checkout, and otherwise
/// what the checkout names and why that is not connected.
pub(crate) const ROW: &str = "(SELECT jsonb_build_object('repository',coalesce(g.repository,''),
        'adopted',coalesce(g.found AND g.repository<>'',false),
        'found',coalesce((SELECT name FROM github_found f WHERE f.project_id=p.id),''),'disconnected',g.repository IS NOT DISTINCT FROM '')
    FROM (SELECT) one LEFT JOIN github_projects g ON g.project_id=p.id)";

/// Add the reason, and look again at one that never had a connection.
pub(crate) fn explain(project: Uuid, github: &mut Value, look: bool) {
    if github["repository"] != "" {
        return;
    }
    let reason = if github["disconnected"] == true {
        Some("disconnected")
    } else {
        if look {
            ask(project);
        }
        looks().get(&project).and_then(|l| l.reason)
    };
    github["reason"] = json!(reason);
}

pub(crate) async fn worker(app: App, stop: tokio::sync::watch::Receiver<bool>) {
    static SLOTS: Semaphore = Semaphore::const_new(3);
    // Every project once after a start, so also those from before this.
    let all = "SELECT p.id FROM projects p
        WHERE NOT EXISTS(SELECT FROM github_found f WHERE f.project_id=p.id)
        OR NOT EXISTS(SELECT FROM github_projects g WHERE g.project_id=p.id)";
    match sqlx::query_scalar(all).fetch_all(&app.db).await {
        Ok(ids) => ids.into_iter().for_each(ask),
        Err(e) => eprintln!("Could not look for GitHub repositories: {e}"),
    }
    run_loop(
        &app,
        stop,
        On {
            name: "GitHub repositories",
            hears: &[],
            wake: Some(&WAKE),
        },
        (),
        |app, _, ()| {
            Box::pin(async move {
                let waiting = super::credential::waiting(&app.db).await?;
                let due: Vec<Uuid> = looks()
                    .iter_mut()
                    .filter(|(id, _)| !waiting.contains(id))
                    .filter_map(|(id, look)| std::mem::take(&mut look.due).then_some(*id))
                    .collect();
                for id in due {
                    let app = app.clone();
                    tokio::spawn(async move {
                        let Ok(_slot) = SLOTS.acquire().await else {
                            return;
                        };
                        match look(&app, id).await {
                            Ok((reason, changed)) => {
                                let at = Instant::now();
                                let before = looks().insert(
                                    id,
                                    Look {
                                        at,
                                        due: false,
                                        reason,
                                    },
                                );
                                if changed || before.is_none_or(|l| l.reason != reason) {
                                    app.changed_in(
                                        What::project(id).on(crate::changes::About::Github),
                                    );
                                }
                            }
                            Err(e) => eprintln!("Could not connect project {id} to GitHub: {e}"),
                        }
                    });
                }
                Ok(REST)
            })
        },
    )
    .await;
}

/// The GitHub repository a remote names, without whatever else is in it.
fn named(remote: &str) -> Option<String> {
    crate::api::repository::browser_url(remote)?
        .strip_prefix("https://github.com/")
        .filter(|name| broker::valid_repository(name))
        .map(str::to_owned)
}

/// What the checkout names, read now or, in a shared project, kept.
async fn origin(db: &PgPool, project: Uuid) -> sqlx::Result<Option<String>> {
    let (path, kept, shared): (String, Option<String>, bool) = sqlx::query_as(
        "SELECT path,(SELECT name FROM github_found f WHERE f.project_id=p.id),
            EXISTS(SELECT FROM members m WHERE m.project_id=p.id AND m.login<>'local')
         FROM projects p WHERE id=$1",
    )
    .bind(project)
    .fetch_one(db)
    .await?;
    let name = match kept.clone().filter(|_| shared) {
        Some(name) => name,
        None => crate::runner::origin(Path::new(&path))
            .await
            .as_deref()
            .and_then(named)
            .unwrap_or_default(),
    };
    if kept.as_ref() != Some(&name) {
        sqlx::query(
            "INSERT INTO github_found(project_id,name) VALUES($1,$2)
             ON CONFLICT(project_id) DO UPDATE SET name=excluded.name",
        )
        .bind(project)
        .bind(&name)
        .execute(db)
        .await?;
    }
    Ok(Some(name).filter(|name| !name.is_empty()))
}

/// Look once: why it stays unconnected, and whether anything changed.
async fn look(app: &App, project: Uuid) -> sqlx::Result<(Option<&'static str>, bool)> {
    let name = origin(&app.db, project).await?;
    // Only the owner connects a project by hand, as its admin.
    let open: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT FROM github_projects WHERE project_id=$1)
            AND EXISTS(SELECT FROM members WHERE project_id=$1 AND login='local' AND role='admin')",
    )
    .bind(project)
    .fetch_one(&app.db)
    .await?;
    if !open {
        return Ok((None, false));
    }
    let Some(name) = name else {
        return Ok((Some("no_remote"), false));
    };
    let repo = Repository {
        db: &app.db,
        project,
        revision: 0,
        name: &name,
    };
    let name = match repo.access().await {
        Ok(Access::Push(name)) => name,
        Ok(Access::NoPush) => return Ok((Some("no_access"), false)),
        Ok(Access::SignedOut) => return Ok((Some("signed_out"), false)),
        Err(_) => return Ok((Some("unreachable"), false)),
    };
    // A person who connected or disconnected it meanwhile has the last word.
    let connected = sqlx::query(
        "INSERT INTO github_projects(project_id,revision,repository,ci,required,found)
         VALUES ($1,1,$2,'off','[]',true) ON CONFLICT DO NOTHING",
    )
    .bind(project)
    .bind(&name)
    .execute(&app.db)
    .await?
    .rows_affected()
        > 0;
    if connected {
        watch::wake();
        crate::conductor::parallel::wake();
    }
    Ok((None, connected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_repository_on_github_is_found_and_nothing_else_of_the_remote() {
        for remote in [
            "https://github.com/example/calculator",
            "https://github.com/example/calculator.git",
            "https://someone:secret@github.com/example/calculator.git",
            "git@github.com:example/calculator.git",
            "ssh://git@github.com/example/calculator.git",
        ] {
            assert_eq!(named(remote).as_deref(), Some("example/calculator"));
        }
        for remote in [
            "https://gitlab.example.test/example/calculator.git",
            "https://github.com.example.test/example/calculator.git",
            "https://github.com:8443/example/calculator.git",
            "http://github.com/example/calculator.git",
            "https://github.com/example/calculator/tree/main",
            "https://github.com/-example/calculator",
            "/srv/git/calculator.git",
        ] {
            assert_eq!(named(remote), None, "{remote}");
        }
    }
}
