//! Draft pull requests before review. When a round's candidate goes to REV,
//! the host pushes it and opens a draft PR, so CI and REV run at the same
//! time; each repair round adds a commit to the same branch. This happens
//! beside the work: a push that fails, a GitHub that does not answer or a
//! refusal of the secret check leaves one short note and the review goes on.
//! `draft_pulls` is the queue, so a restart continues where it stopped, and
//! `open::publish` does only what GitHub does not have yet.
//!
//! The checks at the head come back into the work through `red` and
//! `failing`: `crate::delivery` repairs them like REV's findings.
use super::{
    broker::{Read, Repository, identifies},
    open::{self, Claim, Stop},
    watch,
};
use crate::{
    App,
    changes::{About, What},
    loops::{On, backoff, run_loop},
    vault::{detect, scrub},
};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgExecutor};
use std::{collections::HashMap, time::Duration};
use tokio::sync::{Notify, Semaphore};
use uuid::Uuid;

/// Seconds before a failed push or call is tried again, doubling to an hour.
const RETRY: (f64, f64) = (60.0, 3600.0);
/// The longest the loop sleeps without looking at the table.
const TICK: f64 = 30.0;
/// The end of the failing checks' output one prompt gets, all together.
const OUTPUT: usize = 32 * 1024;

static WAKE: Notify = Notify::const_new();
static SLOTS: Semaphore = Semaphore::const_new(2);

pub(crate) fn wake() {
    WAKE.notify_one();
}

/// Bring this run's pull request up to date soon: its round went to review,
/// or REV approved it. Nothing happens for a project without GitHub or for
/// maintenance, whose PR exists already. With early drafts turned off it
/// opens once the work waits for its merge.
/// In a transaction, call `wake` after it commits.
pub(crate) async fn again<'e>(db: impl PgExecutor<'e>, run: Uuid) -> sqlx::Result<()> {
    keep(db, run, true).await?;
    wake();
    Ok(())
}

/// The pull request was just brought up to date by hand.
pub(super) async fn settled(db: &PgPool, run: Uuid) -> sqlx::Result<()> {
    keep(db, run, false).await
}

async fn keep<'e>(db: impl PgExecutor<'e>, run: Uuid, due: bool) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO draft_pulls(run_id,project_id,next_at)
         SELECT r.id,p.id,CASE WHEN $2 THEN now() END FROM runs r
         JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
         JOIN github_projects g ON g.project_id=p.id AND g.repository<>''
         WHERE r.id=$1 AND (draft_prs_on(p.draft_prs) OR r.delivery->>'stage'='merging') AND r.kind IN ('build','sprint')
           AND r.delivery->>'maintenance_base' IS NULL
           -- It lands on its sprint's branch (`conductor::landing`).
           AND r.delivery#>>'{part,local}' IS DISTINCT FROM 'true'
         ON CONFLICT (run_id) DO UPDATE SET turn=draft_pulls.turn+1,failures=0,
            next_at=CASE WHEN $2 THEN now() END,note=CASE WHEN $2 THEN draft_pulls.note END",
    )
    .bind(run)
    .bind(due)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn worker(app: App, stop: tokio::sync::watch::Receiver<bool>) {
    // What was due or under way when the server stopped is due now.
    if let Err(e) = sqlx::query("UPDATE draft_pulls SET next_at=now() WHERE next_at IS NOT NULL")
        .execute(&app.db)
        .await
    {
        eprintln!("Draft pull requests: could not resume: {e}");
    }
    run_loop(
        &app,
        stop,
        On {
            name: "Draft pull requests",
            hears: &[],
            wake: Some(&WAKE),
        },
        (),
        |app, _, ()| Box::pin(async move { Ok(watch::due_in(tick(app).await?, TICK)) }),
    )
    .await;
}

/// Start what is due, each beside the others. Returns seconds until the next.
async fn tick(app: &App) -> sqlx::Result<f64> {
    // The secret check compares with the vault's values.
    if crate::vault::closed().await {
        return Ok(f64::MAX);
    }
    // Leased for longer than one publication can take, so nothing starts it
    // twice. `turn` tells whether it was asked for again meanwhile.
    let due: Vec<(Uuid, i64)> = sqlx::query_as(
        "UPDATE draft_pulls SET next_at=now()+interval '20 minutes'
         WHERE run_id IN (SELECT run_id FROM draft_pulls WHERE next_at<=now()
             ORDER BY next_at LIMIT 8 FOR UPDATE SKIP LOCKED)
         RETURNING run_id,turn",
    )
    .fetch_all(&app.db)
    .await?;
    for (run, turn) in due {
        let app = app.clone();
        tokio::spawn(async move {
            let Ok(_slot) = SLOTS.acquire().await else {
                return;
            };
            if let Err(e) = process(&app, run, turn).await {
                eprintln!("Draft pull request of {run}: {e:#}");
            }
            wake();
        });
    }
    let next: Option<f64> = sqlx::query_scalar(
        "SELECT extract(epoch FROM min(next_at)-now())::float8 FROM draft_pulls
         WHERE next_at IS NOT NULL",
    )
    .fetch_one(&app.db)
    .await?;
    Ok(next.unwrap_or(f64::MAX))
}

async fn process(app: &App, run: Uuid, turn: i64) -> anyhow::Result<()> {
    let Some(claim) = Claim::take(run) else {
        // "Open pull request" is at it right now.
        return Ok(ended(app, run, turn, None, Some(1.0)).await?);
    };
    let work = open::load(app, run).await?;
    let paused: bool = sqlx::query_scalar("SELECT work_on_hold(r) FROM runs r WHERE id=$1")
        .bind(run)
        .fetch_optional(&app.db)
        .await?
        .unwrap_or_default();
    if paused {
        sqlx::query("UPDATE draft_pulls SET next_at=NULL WHERE run_id=$1 AND turn=$2")
            .bind(run)
            .bind(turn)
            .execute(&app.db)
            .await?;
        return Ok(());
    }
    let published = match &work {
        Some(work) if wanted(app, work).await? => open::publish(app, work).await,
        _ => Ok(()),
    };
    drop(claim);
    match (published, work) {
        (Ok(()), _) => {
            ended(app, run, turn, None, None).await?;
            crate::delivery::ci::reopen(app, run).await?;
        }
        (Err(Stop::Refused(findings)), Some(work)) => {
            // Another try changes nothing: a repair or an Allow does.
            let note = super::boundary::note(&findings);
            open::refuse(app, &work, findings).await?;
            ended(app, run, turn, Some(note), None).await?;
            sqlx::query(
                "UPDATE runs SET status='blocked',finished_at=now(),progress=$2
                 WHERE id=$1 AND status='running' AND delivery->>'stage'='merging' AND NOT cancel_requested",
            )
            .bind(run)
            .bind(note)
            .execute(&app.db)
            .await?;
            app.changed_in(What::of(run).on(About::Github));
        }
        (Err(Stop::Failed { note, .. }), _) => {
            let failures: i32 = sqlx::query_scalar(
                "UPDATE draft_pulls d SET failures=d.failures+1 FROM runs r WHERE d.run_id=$1 AND r.id=d.run_id
                 RETURNING d.failures",
            )
            .bind(run)
            .fetch_one(&app.db)
            .await?;
            let next = backoff(failures, RETRY.0, RETRY.1, None).map(watch::secs);
            let note = format!("Draft PR waiting · {note}");
            ended(app, run, turn, Some(&note), next).await?;
        }
        (Err(Stop::Refused(_)), None) => {}
    }
    Ok(())
}

/// Whether this round belongs on GitHub now. Without early drafts only an
/// approved tree does: of work that waits for its merge, or where a pull
/// request is already open.
async fn wanted(app: &App, work: &open::Work) -> sqlx::Result<bool> {
    if work.repository.is_none() {
        return Ok(false);
    }
    if work.early {
        return Ok(work.approved || work.in_review);
    }
    if work.merging {
        return Ok(work.approved);
    }
    Ok(work.approved
        && sqlx::query_scalar("SELECT EXISTS(SELECT FROM pull_requests WHERE run_id=$1)")
            .bind(work.run)
            .fetch_one(&app.db)
            .await?)
}

/// Record how it went. Asked for again meanwhile, it stays due.
async fn ended(
    app: &App,
    run: Uuid,
    turn: i64,
    note: Option<&str>,
    next: Option<f64>,
) -> sqlx::Result<()> {
    let owner: Option<String> = sqlx::query_scalar(
        "UPDATE draft_pulls d SET note=$3,
            wait_since=CASE WHEN $3::text IS NULL THEN NULL ELSE coalesce(d.wait_since,now()) END,
            next_at=CASE WHEN d.turn<>$2 THEN d.next_at
                WHEN $4::float8 IS NOT NULL THEN now()+$4*interval '1 second' END,
            failures=CASE WHEN $3::text IS NULL THEN 0 ELSE d.failures END
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE d.run_id=$1 AND r.id=d.run_id RETURNING c.owner_login",
    )
    .bind(run)
    .bind(turn)
    .bind(note)
    .bind(next)
    .fetch_optional(&app.db)
    .await?;
    if let Some(owner) = owner {
        app.private_changed_in(&owner, What::of(run).on(About::Github));
    }
    crate::conductor::parallel::wake();
    Ok(())
}

/// The notes to show in one project: why GitHub does not have a run's latest
/// round yet, by run.
pub(super) async fn notes(
    db: &PgPool,
    project: Uuid,
    login: &str,
) -> sqlx::Result<HashMap<Uuid, String>> {
    Ok(sqlx::query_as::<_, (Uuid, String)>(
        "SELECT d.run_id,n.note FROM draft_pulls d JOIN runs r ON r.id=d.run_id
         JOIN conversations c ON c.id=r.conversation_id
         CROSS JOIN LATERAL (SELECT CASE WHEN $3::text IS NOT NULL AND d.next_at IS NOT NULL
            AND NOT r.cancel_requested AND r.status<>'cancelled' THEN $3 ELSE d.note END AS note) n
         WHERE d.project_id=$1 AND n.note IS NOT NULL AND c.owner_login=$2
         ORDER BY r.created_at DESC LIMIT 200",
    )
    .bind(project)
    .bind(login)
    .bind(
        crate::vault::closed()
            .await
            .then(|| crate::vault::wait_line(login)),
    )
    .fetch_all(db)
    .await?
    .into_iter()
    .collect())
}

// ---------------------------------------------------------------- the checks

#[derive(sqlx::FromRow)]
struct Head {
    id: Uuid,
    project_id: Uuid,
    head_sha: String,
    base_sha: String,
    repository: String,
    revision: i64,
    readable: bool,
}

/// The host's pull request whose head is exactly this round's tree.
async fn head(db: &PgPool, run: Uuid, tree: &str) -> sqlx::Result<Option<Head>> {
    sqlx::query_as(
        "SELECT p.id,p.project_id,p.head_sha,p.base_sha,g.repository,g.revision,
                p.failure_class IS NULL AS readable
         FROM pull_requests p JOIN draft_pulls d ON d.run_id=p.run_id
         JOIN github_projects g ON g.project_id=p.project_id AND lower(g.repository)=lower(p.repository)
         WHERE p.run_id=$1 AND p.pushed_tree=$2 AND p.state='open'",
    )
    .bind(run)
    .bind(tree)
    .fetch_optional(db)
    .await
}

/// The names of the checks that failed on GitHub for exactly this round's
/// tree, as last read, or read now when `now`. None while they are running,
/// passed or unknown: CI never holds up the review.
pub(crate) async fn red(app: &App, run: Uuid, tree: &str, now: bool) -> Option<Vec<String>> {
    let read = async {
        let Some(head) = head(&app.db, run, tree).await? else {
            return Ok(None);
        };
        if now && head.readable {
            let fresh = watch::confirm(app, head.id, &head.head_sha);
            if let Ok(done) = tokio::time::timeout(Duration::from_secs(20), fresh).await {
                done?;
            }
        }
        sqlx::query_scalar::<_, sqlx::types::Json<Vec<String>>>(
            "SELECT ci_checks->'failing' FROM pull_requests
             WHERE id=$1 AND state='open' AND ci_state='red' AND head_sha=$2 AND ci_head=$2
               AND coalesce(observed_head,head_sha)=$2",
        )
        .bind(head.id)
        .bind(&head.head_sha)
        .fetch_optional(&app.db)
        .await
    };
    match read.await {
        Ok(found) => found.map(|f| f.0).filter(|names| !names.is_empty()),
        Err(e) => {
            eprintln!("Could not read the checks of {run}: {e}");
            None
        }
    }
}

/// The checks that failed for one tree, with what a model needs to judge
/// them. The text is untrusted output, masked, and is never stored.
pub(crate) struct Failing {
    pub names: Vec<String>,
    pub text: String,
}

pub(crate) async fn failing(app: &App, run: Uuid, tree: &str) -> Option<Failing> {
    let names = red(app, run, tree, false).await?;
    let detail = async {
        let head = head(&app.db, run, tree).await.ok()??;
        details(&app.db, &head, &names).await
    };
    let found = tokio::time::timeout(Duration::from_secs(60), detail)
        .await
        .ok()
        .flatten()
        .filter(|found| !found.is_empty())
        // Named is enough to go on when GitHub won't give more.
        .unwrap_or_else(|| {
            names
                .iter()
                .map(|n| json!({"check": clean(n), "output": "not available"}))
                .collect()
        });
    Some(Failing {
        names,
        text: json!(found).to_string(),
    })
}

/// How a named check stands on the base commit.
fn on_base<'a>(base: Option<&'a Value>, name: &str) -> &'a str {
    let Some(rows) = base.and_then(|v| v["check_runs"].as_array()) else {
        return "unknown";
    };
    match rows.iter().find(|r| r["name"] == name) {
        Some(r) => r["conclusion"].as_str().unwrap_or("not finished"),
        None => "did not run",
    }
}

async fn details(db: &PgPool, head: &Head, names: &[String]) -> Option<Vec<Value>> {
    let repo = Repository {
        db,
        project: head.project_id,
        revision: head.revision,
        name: &head.repository,
    };
    let sha = head.head_sha.as_str();
    let page = repo.get(Read::Checks(sha)).await.ok();
    let base = repo.get(Read::Checks(&head.base_sha)).await.ok();
    let named = |v: &Value| v.as_str().is_some_and(|n| names.iter().any(|m| m == n));
    let room = OUTPUT / names.len().max(1);
    let mut found = Vec::new();
    let runs = page.as_ref().and_then(|p| p["check_runs"].as_array());
    for run in runs.into_iter().flatten() {
        let Some(id) = run["id"].as_i64() else {
            continue;
        };
        let conclusion = run["conclusion"].as_str().unwrap_or_default();
        if !named(&run["name"])
            || matches!(conclusion, "" | "success" | "neutral" | "skipped")
            || run["head_sha"] != sha
            || !identifies(repo.name, &run["url"], &format!("check-runs/{id}"))
        {
            continue;
        }
        let name = run["name"].as_str().unwrap_or_default();
        found.push(json!({
            "check": clean(name), "result": clean(conclusion), "on_base": clean(on_base(base.as_ref(), name)),
            "output": output(&repo, id, run["app"]["slug"] == "github-actions", room).await,
        }));
    }
    let statuses = if names.len() > found.len() {
        repo.get(Read::Statuses(sha)).await.ok()
    } else {
        None
    };
    let mut seen: Vec<&str> = Vec::new();
    for row in statuses.iter().filter_map(Value::as_array).flatten() {
        let Some(name) = row["context"].as_str() else {
            continue;
        };
        // Newest first: an older report of the same check no longer counts.
        if seen.contains(&name) {
            continue;
        }
        seen.push(name);
        if named(&row["context"]) && matches!(row["state"].as_str(), Some("failure" | "error")) {
            found.push(json!({
                "check": clean(name), "result": row["state"], "on_base": "unknown",
                "output": tail(&clean(row["description"].as_str().unwrap_or_default()), room),
            }));
        }
    }
    Some(found)
}

/// The end of a check's output: the job log for GitHub Actions, whose check
/// run and job share an ID, else what the check itself reported.
async fn output(repo: &Repository<'_>, id: i64, actions: bool, room: usize) -> String {
    if actions && let Ok(log) = repo.job_log_tail(id).await {
        return tail(relevant(&clean(&log)), room);
    }
    let mut text = String::new();
    if let Ok(run) = repo.get(Read::CheckRun(id)).await {
        for part in ["title", "summary", "text"] {
            if let Some(part) = run["output"][part].as_str() {
                text += &format!("{part}: {part_text}\n", part_text = part.trim());
            }
        }
    }
    if let Ok(notes) = repo.get(Read::Annotations(id)).await {
        for note in notes.as_array().into_iter().flatten().take(50) {
            text += &format!(
                "{}:{} {}\n",
                note["path"].as_str().unwrap_or_default(),
                note["start_line"],
                note["message"].as_str().unwrap_or_default()
            );
        }
    }
    if text.trim().is_empty() {
        return "not available".into();
    }
    tail(&clean(&text), room)
}

/// Everything up to a few lines after the last error a job log marks: the
/// clean-up that follows it says nothing.
fn relevant(log: &str) -> &str {
    let Some(at) = log.rfind("##[error]") else {
        return log;
    };
    let end = log[at..]
        .match_indices('\n')
        .nth(5)
        .map_or(log.len(), |(i, _)| at + i);
    &log[..end]
}

fn tail(text: &str, room: usize) -> String {
    let text = text.trim();
    let cut = text.ceil_char_boundary(text.len().saturating_sub(room));
    text[cut..].to_owned()
}

/// GitHub's text without terminal codes, control characters, Actions' own
/// timestamps or vault values.
fn clean(text: &str) -> String {
    detect::seen(detect::At::new("GitHub", detect::Direction::Command), text);
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}');
        let stamped = line
            .split_once(' ')
            .filter(|(s, _)| {
                (20..=30).contains(&s.len()) && s.ends_with('Z') && s.as_bytes()[10] == b'T'
            })
            .map_or(line, |(_, rest)| rest);
        let mut chars = stamped.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' {
                if chars.next_if_eq(&'[').is_some() {
                    while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
                }
            } else if c == '\t' || !c.is_control() {
                out.push(c);
            }
        }
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    scrub::scrub_owned(out)
}

// ---------------------------------------------------------------- one branch

/// The parents of a head the host itself made for this project on `base`
/// with exactly this tree. A branch with repair rounds has several commits;
/// their IDs are hashes, so a recorded head fixes every commit down to the
/// base, or to the one that brought that base in. None for a commit anyone
/// else made.
pub(super) async fn recorded_parents(
    db: &PgPool,
    project: Uuid,
    base: &str,
    tree: &str,
    head: &str,
) -> sqlx::Result<Option<Vec<String>>> {
    sqlx::query_scalar(
        "WITH RECURSIVE up AS (
             SELECT run_id,parent_sha,second_parent,array_remove(ARRAY[parent_sha,second_parent],NULL) AS parents,
                 1 AS depth FROM branch_commits
             WHERE project_id=$1 AND head_sha=$4 AND base_sha=$2 AND tree=$3
             UNION ALL
             SELECT b.run_id,b.parent_sha,b.second_parent,up.parents,up.depth+1 FROM up JOIN branch_commits b
               ON b.run_id=up.run_id AND b.head_sha=up.parent_sha
             WHERE up.parent_sha<>$2 AND up.second_parent IS DISTINCT FROM $2 AND up.depth<10000)
         SELECT parents FROM up WHERE parent_sha=$2 OR second_parent=$2 LIMIT 1",
    )
    .bind(project)
    .bind(base)
    .bind(tree)
    .bind(head)
    .fetch_optional(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_log_is_cut_to_what_failed() {
        let log = "2026-01-02T03:04:05.1234567Z \u{1b}[31mFAILED\u{1b}[0m tests/add.py\n\
                   2026-01-02T03:04:06.1234567Z ##[error]Process completed with exit code 1.\n\
                   Post job\u{7} cleanup.\nplain 2026";
        let text = clean(log);
        assert!(text.starts_with("FAILED tests/add.py\n##[error]Process"));
        assert!(text.ends_with("Post job cleanup.\nplain 2026"));
        let long = format!("##[error]boom\n{}", "cleanup\n".repeat(50));
        assert_eq!(relevant(&long).matches("cleanup").count(), 5);
        assert_eq!(tail("ééé", 3), "é");
        assert_eq!(tail(" short ", 100), "short");
    }

    #[test]
    fn the_base_says_whether_a_check_was_red_before() {
        let base = json!({"check_runs": [{"name": "test", "conclusion": "failure"},
            {"name": "lint", "conclusion": null}]});
        assert_eq!(on_base(Some(&base), "test"), "failure");
        assert_eq!(on_base(Some(&base), "lint"), "not finished");
        assert_eq!(on_base(Some(&base), "build"), "did not run");
        assert_eq!(on_base(None, "test"), "unknown");
    }
}
