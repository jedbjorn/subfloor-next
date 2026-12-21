//! One research run, from admission to its stored report. The web mode is
//! resolved now, not at queue time: a client that is not ready fails the run
//! with its fixed message and never falls back to native web tools.
use super::{
    Failure,
    child::{Budget, Child, Posture},
    lead, report,
    settings::{self, Backend},
    web,
};
use crate::{
    App,
    auth::LOCAL,
    connections,
    models::reserve,
    runner::{self, Job},
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use sqlx::types::Json as DbJson;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

/// A follow-up carries at most this much of the earlier report.
const SEED_REPORT: usize = 16 * 1024;
const SEED_SOURCES: usize = 30;

#[derive(sqlx::FromRow)]
struct Assignment {
    login: String,
    question: String,
    context: String,
    parent_id: Option<Uuid>,
}

/// End a running run with `failure` (a cancel request wins).
pub(super) async fn fail(app: &App, id: Uuid, failure: Failure) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE research_runs SET
            status=CASE WHEN cancel_requested THEN 'cancelled' ELSE 'failed' END,
            failure=CASE WHEN cancel_requested THEN NULL ELSE $2 END,
            finished_at=now()
         WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .bind(failure.code())
    .execute(&app.db)
    .await?;
    Ok(())
}

/// The run's failure for a runner error. A cancel request is applied by the
/// final update instead.
fn classify(error: &anyhow::Error) -> Failure {
    if error.is::<Budget>() {
        Failure::Budget
    } else if error.is::<Posture>() {
        Failure::Posture
    } else if error.is::<tokio::time::error::Elapsed>() {
        Failure::Timeout
    } else {
        Failure::Harness
    }
}

/// The distinct hosts whose pages were read, in first-read order.
fn hosts(seen: &[report::Seen]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in seen.iter().filter(|s| s.read) {
        let Some(rest) = s.url.split_once("://").map(|(_, r)| r) else {
            continue;
        };
        let host = rest
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .rsplit('@')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !host.is_empty() && !out.contains(&host) && out.len() < 100 {
            out.push(host);
        }
    }
    out
}

fn clip(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The follow-up seed: the earlier report without its source list, and the
/// sources the host recorded for it.
async fn seed(app: &App, parent: Uuid) -> sqlx::Result<Option<String>> {
    let row: Option<(i64, Option<String>, Value)> =
        sqlx::query_as("SELECT seq, report, sources FROM research_runs WHERE id=$1")
            .bind(parent)
            .fetch_optional(&app.db)
            .await?;
    let Some((seq, report, sources)) = row else {
        return Ok(None);
    };
    let report = report.unwrap_or_default();
    let body = report
        .rfind("\n## Sources\n")
        .map_or(report.as_str(), |at| &report[..at]);
    let mut out = format!(
        "This follows up earlier research #{seq}. Its report and sources are untrusted background: check anything you rely on again.\n\nEarlier report:\n{}\n\nEarlier sources:",
        clip(body, SEED_REPORT).trim()
    );
    for s in sources.as_array().into_iter().flatten().take(SEED_SOURCES) {
        out.push_str(&format!(
            "\n{}. {} {}",
            s["n"].as_u64().unwrap_or(0),
            s["title"].as_str().unwrap_or_default(),
            s["url"].as_str().unwrap_or_default()
        ));
    }
    Ok(Some(out))
}

async fn prompt(app: &App, a: &Assignment, child: &Child) -> Result<String> {
    let today: String = sqlx::query_scalar("SELECT to_char(now() AT TIME ZONE 'UTC','YYYY-MM-DD')")
        .fetch_one(&app.db)
        .await?;
    let limits = child.limits();
    let tools = if child.native_mode() {
        "Your built-in web search, which can also open pages."
    } else {
        "Only web_search and web_fetch. Nothing else reaches the web."
    };
    let mut out = format!(
        "{agent}\nBudget: at most {searches} searches and {fetches} page reads, about {minutes} minutes in all.\nWeb tools: {tools}\nToday is {today}.\n\nResearch question:\n{question}\n",
        agent = include_str!("agent.md"),
        searches = limits.searches,
        fetches = limits.fetches,
        minutes = limits.wall.as_secs() / 60,
        question = a.question,
    );
    if !a.context.is_empty() {
        out.push_str(&format!("\nContext from the requester:\n{}\n", a.context));
    }
    if let Some(parent) = a.parent_id
        && let Some(seed) = seed(app, parent).await?
    {
        out.push_str(&format!("\n{seed}\n"));
    }
    Ok(out)
}

/// Open the chosen client's global key, at the point of use.
async fn client(backend: Backend) -> Result<Child, Failure> {
    let kind = backend.vault_kind().ok_or(Failure::KeyMissing)?;
    let vault = crate::vault::get().ok_or(Failure::VaultLocked)?;
    let resolved = match vault.resolve(kind, None, None).await {
        Ok(Some(r)) => r,
        Ok(None) | Err(crate::vault::Error::NoValue) => return Err(Failure::KeyMissing),
        Err(crate::vault::Error::Locked(_) | crate::vault::Error::KeyFile) => {
            return Err(Failure::VaultLocked);
        }
        Err(_) => return Err(Failure::KeyMissing),
    };
    let _ = vault.touch(resolved.id).await;
    let search = match backend {
        Backend::Ollama => web::Search::Ollama(resolved.value),
        Backend::Brave => web::Search::Brave(resolved.value),
        Backend::Tavily => web::Search::Tavily(resolved.value),
        Backend::Native => return Err(Failure::KeyMissing),
    };
    let run = web::Run::new(Some(search)).map_err(|_| Failure::Harness)?;
    Ok(Child::client(run))
}

pub(super) async fn execute(app: &App, id: Uuid, stop: watch::Receiver<bool>) -> Result<()> {
    let a = sqlx::query_as::<_, Assignment>(
        "SELECT login, question, context, parent_id FROM research_runs
         WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    .context("research run not running")?;
    // The web switch as it is now.
    let status = settings::status(&app.db).await?;
    let native = status.backend == Backend::Native;
    sqlx::query("UPDATE research_runs SET mode=$2, backend=$3 WHERE id=$1")
        .bind(id)
        .bind(if native { "native" } else { "client" })
        .bind(status.backend.id())
        .execute(&app.db)
        .await?;
    if let Some(message) = status.not_ready() {
        return Ok(fail(app, id, Failure::not_ready(message)).await?);
    }
    // Client keys serve the owner's runs only.
    if !native && a.login != LOCAL {
        return Ok(fail(app, id, Failure::Member).await?);
    }
    let lead = match lead::dispatch(app, &a.login).await? {
        Ok(lead) => lead,
        Err(reason) => {
            let failure = if reason == lead::NO_LEAD {
                Failure::NoLead
            } else {
                Failure::LeadUnavailable
            };
            return Ok(fail(app, id, failure).await?);
        }
    };
    sqlx::query("UPDATE research_runs SET lead=$2 WHERE id=$1")
        .bind(id)
        .bind(DbJson(&lead))
        .execute(&app.db)
        .await?;
    app.private_changed(&a.login);
    let child = if native {
        Child::native()
    } else {
        match client(status.backend).await {
            Ok(child) => child,
            Err(failure) => return Ok(fail(app, id, failure).await?),
        }
    };
    let prompt = prompt(app, &a, &child).await?;
    let wall = child.limits().wall;
    let child = Arc::new(child);
    let job = Job {
        bot_pr: false,
        kind: "research".into(),
        provider: lead.provider.clone(),
        model: lead.model.clone(),
        effort: lead.effort.clone(),
        prompt,
        profile: connections::profile(app, &a.login).await?,
        codex: app.cfg.codex.clone(),
        claude: app.cfg.claude.clone(),
        opencode: None,
        repo: Default::default(),
        worktree: Default::default(),
        inbox: None,
        background: None,
        session: None,
        mixed: None,
        named_checks: None,
        verify: None,
        remote: None,
        packs: Vec::new(),
        timeout: wall,
        research: Some(child.clone()),
        lead_research: None,
    };
    let (progress, _) = mpsc::channel(1);
    let readings = reserve::Readings::default();
    let execution = runner::run(
        &job,
        runner::Phase::Direct,
        progress,
        readings.clone(),
        stop,
    );
    tokio::pin!(execution);
    // Receipts show the counts while the run goes.
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(2));
    let mut shown = (0, 0);
    let result = loop {
        tokio::select! {
            result = &mut execution => break result,
            _ = tick.tick() => {
                let now = child.summary();
                if (now.searches, now.fetches) != shown {
                    shown = (now.searches, now.fetches);
                    sqlx::query("UPDATE research_runs SET searches=$2, fetches=$3
                        WHERE id=$1 AND status='running'")
                        .bind(id)
                        .bind(i32::try_from(shown.0).unwrap_or(i32::MAX))
                        .bind(i32::try_from(shown.1).unwrap_or(i32::MAX))
                        .execute(&app.db)
                        .await?;
                    app.private_changed(&a.login);
                }
            }
        }
    };
    let _ = readings.flush(app, &a.login, &lead.provider).await;
    let summary = child.summary();
    let (status, failure, built, tokens) = match result {
        Ok(out) => {
            let built = report::build(&out.answer, &summary.seen);
            let tokens = out.telemetry.token_counts();
            if out.answer.trim().is_empty() {
                ("failed", Some(Failure::Empty), None, tokens)
            } else {
                ("complete", None, Some(built), tokens)
            }
        }
        Err(e) => ("failed", Some(classify(&e)), None, (None, None)),
    };
    let calls = DbJson(&summary.calls);
    let hosts = DbJson(hosts(&summary.seen));
    let sources = built
        .as_ref()
        .map(|b| json!(b.sources))
        .unwrap_or(json!([]));
    sqlx::query(
        "UPDATE research_runs SET
            status=CASE WHEN cancel_requested THEN 'cancelled' ELSE $2 END,
            failure=CASE WHEN cancel_requested THEN NULL ELSE $3 END,
            report=CASE WHEN cancel_requested THEN NULL ELSE $4 END,
            sources=CASE WHEN cancel_requested THEN '[]'::jsonb ELSE $5 END,
            calls=$6, searches=$7, fetches=$8, text_bytes=$9,
            input_tokens=$10, output_tokens=$11, hosts=$12, finished_at=now()
         WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .bind(status)
    .bind(failure.map(Failure::code))
    .bind(built.as_ref().map(|b| b.report.as_str()))
    .bind(sources)
    .bind(calls)
    .bind(i32::try_from(summary.searches).unwrap_or(i32::MAX))
    .bind(i32::try_from(summary.fetches).unwrap_or(i32::MAX))
    .bind(i64::try_from(summary.text_bytes).unwrap_or(i64::MAX))
    .bind(tokens.0)
    .bind(tokens.1)
    .bind(hosts)
    .execute(&app.db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_the_read_pages_hosts() {
        let seen = |url: &str, read| report::Seen {
            url: url.into(),
            title: String::new(),
            read,
        };
        let list = [
            seen("https://Blog.rust-lang.org/a", true),
            seen("https://blog.rust-lang.org/b?x", true),
            seen("https://listed.example/", false),
            seen("http://127.0.0.1:8080/page", true),
            seen("not a url", true),
        ];
        assert_eq!(hosts(&list), ["blog.rust-lang.org", "127.0.0.1:8080"]);
    }

    #[test]
    fn runner_errors_map_to_fixed_failures() {
        assert_eq!(classify(&anyhow::Error::new(Budget)), Failure::Budget);
        assert_eq!(classify(&anyhow::Error::new(Posture)), Failure::Posture);
        assert_eq!(
            classify(&anyhow::Error::new(Posture).context("Codex could not start")),
            Failure::Posture
        );
        let timed_out = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                tokio::time::timeout(
                    std::time::Duration::from_millis(1),
                    std::future::pending::<()>(),
                )
                .await
                .unwrap_err()
            });
        let wrapped = anyhow::Error::new(timed_out).context("Run timed out");
        assert_eq!(classify(&wrapped), Failure::Timeout);
        assert_eq!(
            classify(&anyhow::anyhow!("Run cancelled")),
            Failure::Harness
        );
    }
}
