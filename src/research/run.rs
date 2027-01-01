//! One research run, from admission to its stored report. The web mode is
//! resolved now, not at queue time: a client that is not ready fails the run
//! with its fixed message and never falls back to native web tools.
use super::{
    Failure,
    child::{Budget, Call, Child, Posture},
    egress::{self, Hit},
    eyes, lead, report,
    settings::{self, Backend},
    web,
};
use crate::{
    App, connections,
    models::{Lead, reserve},
    resume,
    runner::{
        self, Job,
        limits::{Limited, now},
    },
};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use sqlx::types::Json as DbJson;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

/// A follow-up carries at most this much of the earlier report.
const SEED_REPORT: usize = 16 * 1024;
/// An egress lease outlives the run's wall clock by this much at most; the
/// run revokes it as soon as it ends.
const LEASE_MARGIN: std::time::Duration = std::time::Duration::from_secs(60);
const SEED_SOURCES: usize = 30;

#[derive(sqlx::FromRow)]
struct Assignment {
    login: String,
    question: String,
    context: String,
    parent_id: Option<Uuid>,
    size: Option<DbJson<super::Size>>,
    project_id: Option<Uuid>,
    conversation_id: Option<Uuid>,
    delegated: bool,
    subagent_choice: Option<DbJson<lead::Choice>>,
}

impl Assignment {
    fn limits(&self) -> web::Limits {
        self.size.as_ref().map(|s| s.0).unwrap_or_default().limits()
    }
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

/// Queue a run again with the same question: at once, or at `until` (Unix
/// seconds) after a usage limit. A cancel request wins.
async fn again(app: &App, id: Uuid, until: Option<i64>, limited: bool) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE research_runs SET
            status=CASE WHEN cancel_requested THEN 'cancelled' ELSE 'queued' END,
            finished_at=CASE WHEN cancel_requested THEN now() END,
            wait_until=CASE WHEN NOT cancel_requested THEN to_timestamp($2) END,
            limit_tries=limit_tries+$3::int,searches=0,fetches=0
         WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .bind(until.map(|at| at as f64))
    .bind(limited)
    .execute(&app.db)
    .await?;
    Ok(())
}

/// At a usage limit another available lead takes over once; otherwise the
/// run waits for the reset, or tries again less and less often.
async fn limited(app: &App, id: Uuid, login: &str, limit: &Limited) -> Result<()> {
    let (tries, pinned): (i32, bool) = sqlx::query_as(
        "SELECT limit_tries,subagent_choice IS NOT NULL FROM research_runs WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    if !pinned
        && tries == 0
        && let Ok(lead) = lead::dispatch(app, login).await?
        && lead.provider != limit.provider
    {
        return Ok(again(app, id, None, true).await?);
    }
    let until = resume::reset(app, login, limit)
        .await
        .unwrap_or_else(|| now() + resume::gap(tries));
    Ok(again(app, id, Some(until), true).await?)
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

/// A destination as the egress audit names it: `host` on 443 or 80,
/// `host:port` otherwise.
fn label(hit: &Hit) -> String {
    match hit.port {
        443 | 80 => hit.host.clone(),
        port => format!("{}:{port}", hit.host),
    }
}

/// The run's hosts: with an egress lease, every destination the proxy
/// carried (it saw no URLs); otherwise the distinct hosts of read pages.
fn audited_hosts(seen: &[report::Seen], egress: &[Hit]) -> Vec<String> {
    if egress.is_empty() {
        return hosts(seen);
    }
    let mut out: Vec<String> = Vec::new();
    for hit in egress {
        let name = label(hit);
        if !out.contains(&name) && out.len() < 100 {
            out.push(name);
        }
    }
    out
}

/// Egress destinations as audit rows beside the tool calls.
fn egress_calls(egress: &[Hit]) -> impl Iterator<Item = Call> + '_ {
    egress.iter().take(100).map(|hit| Call {
        tool: "egress".to_owned(),
        target: format!("{}:{}", hit.host, hit.port),
        status: "ok".to_owned(),
        results: None,
        bytes: usize::try_from(hit.bytes).ok(),
    })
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
        "Your built-in web tools: search, and opening pages."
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

/// Open `login`'s global key for the chosen client, at the point of use.
async fn client(login: &str, backend: Backend, limits: web::Limits) -> Result<web::Run, Failure> {
    let kind = backend.vault_kind().ok_or(Failure::KeyMissing)?;
    let vault = crate::vault::get().ok_or(Failure::VaultLocked)?;
    let resolved = match vault.resolve(login, kind, None, None).await {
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
    web::Run::new(Some(search), limits).map_err(|_| Failure::Harness)
}

pub(super) async fn execute(app: &App, id: Uuid, stop: watch::Receiver<bool>) -> Result<()> {
    let a = sqlx::query_as::<_, Assignment>(
        "SELECT login, question, context, parent_id, size, project_id, conversation_id,
             subagent_origin IS NOT NULL AS delegated, subagent_choice FROM research_runs
         WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    .context("research run not running")?;
    // The web switch as it is now.
    let status = settings::status(&app.db, &a.login).await?;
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
    let route = if let Some(choice) = a.subagent_choice.as_deref() {
        let statuses = lead::current(app, &a.login, Some(choice)).await?;
        lead::select(&statuses, Some(choice))
    } else {
        lead::dispatch(app, &a.login).await?
    };
    let lead = match route {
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
    app.private_changed_in(&a.login, super::touched(a.conversation_id));
    let mut child = if native {
        Child::native(a.limits())
    } else {
        let eyes = eyes::Others {
            app: app.clone(),
            login: a.login.clone(),
            project: a.project_id,
            lead: lead.clone(),
            question: a.question.clone(),
            found: Default::default(),
        };
        match client(&a.login, status.backend, a.limits()).await {
            // A delegated brief never starts another model for pictures.
            Ok(run) if a.delegated => Child::client(run, a.limits()),
            Ok(run) => Child::client(run.with_eyes(eyes), a.limits()),
            Err(failure) => return Ok(fail(app, id, failure).await?),
        }
    };
    let wall = child.limits().wall;
    // A sandboxed native harness reaches the web only through this run's
    // egress lease, revoked when the run ends.
    if native && matches!(lead.provider.as_str(), "claude" | "opencode") {
        match egress::lease(wall + LEASE_MARGIN) {
            Some(lease) => child = child.with_egress(lease),
            None => return Ok(fail(app, id, Failure::Harness).await?),
        }
    }
    // OpenCode gets the person's vault key only as a key-proxy run token.
    let opencode = if lead.provider == "opencode" {
        match runner::opencode::Launch::new(app, &a.login, None, lead.model.as_deref(), Some(wall))
            .await
        {
            Ok(launch) => Some(launch),
            Err(e) => {
                let reason = crate::vault::scrub::scrub_owned(format!("{e:#}"));
                eprintln!("Research run {id} could not start OpenCode: {reason}");
                return Ok(fail(app, id, Failure::Harness).await?);
            }
        }
    } else {
        None
    };
    let prompt = prompt(app, &a, &child).await?;
    let child = Arc::new(child);
    let job = Job {
        closing: false,
        bot_pr: false,
        kind: "research".into(),
        provider: lead.provider.clone(),
        model: lead.model.clone(),
        effort: lead.effort.clone(),
        prompt,
        profile: connections::profile(app, &a.login).await?,
        codex: app.cfg.codex.clone(),
        claude: app.cfg.claude.clone(),
        opencode,
        repo: Default::default(),
        worktree: Default::default(),
        inbox: None,
        background: None,
        marks: None,
        session: None,
        mixed: None,
        named_checks: None,
        verify: None,
        remote: None,
        packs: Vec::new(),
        timeout: Some(wall),
        research: Some(child.clone()),
        lead_research: None,
        records: None,
        machines: None,
        verifying: false,
        browser: None,
        questions: None,
        commands: Default::default(),
        scope: Vec::new(),
        full: None,
        pictures: Vec::new(),
        rules: None,
        author: None,
        test_files: None,
        schema: None,
    };
    let awake = resume::Awake::now();
    let (progress, _) = mpsc::channel(1);
    let readings = reserve::Readings::default();
    // Findings in a research run belong to the chat that asked, if any.
    let (project, chat, run) = sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>, Option<Uuid>)>(
        "SELECT project_id,conversation_id,parent_run_id FROM research_runs WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?
    .unwrap_or_default();
    if a.delegated {
        // Recheck the assignment and membership after waiting. Only now is
        // the research subagent actually executing.
        sqlx::query_scalar::<_, Uuid>(
            "UPDATE research_runs x SET subagent_live=true
             WHERE id=$1 AND status='running' AND NOT cancel_requested
               AND EXISTS (SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id
                 WHERE r.id=x.parent_run_id AND c.id=x.conversation_id AND c.owner_login=x.login
                 AND c.project_id IS NOT DISTINCT FROM x.project_id
                 AND (c.project_id IS NULL OR EXISTS (SELECT FROM members m
                    WHERE m.project_id=c.project_id AND m.login=c.owner_login)))
             RETURNING id",
        )
        .bind(id)
        .fetch_one(&app.db)
        .await?;
        app.private_changed_in(&a.login, super::touched(a.conversation_id));
    }
    let execution = crate::vault::detect::within(
        crate::vault::detect::Scope { project, chat, run },
        runner::run(
            &job,
            runner::Phase::Direct,
            progress,
            readings.clone(),
            stop,
        ),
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
                    app.private_changed_in(&a.login, super::touched(a.conversation_id));
                }
            }
        }
    };
    child.close_egress();
    if a.delegated {
        sqlx::query("UPDATE research_runs SET subagent_live=false WHERE id=$1")
            .bind(id)
            .execute(&app.db)
            .await?;
        app.private_changed_in(&a.login, super::touched(a.conversation_id));
    }
    let _ = readings.flush(app, &a.login, &lead.provider).await;
    if let Err(error) = &result {
        // The row stays: the next start queues it again.
        if resume::stopping() {
            return Ok(());
        }
        if let Some(limit) = error.downcast_ref::<Limited>() {
            return limited(app, id, &a.login, limit).await;
        }
        if awake.slept() {
            return Ok(again(app, id, None, false).await?);
        }
    }
    let summary = child.summary();
    let mut lead = lead;
    let (status, failure, built, tokens) = match result {
        Ok(out) => {
            // Record the model an alias stood for, as the harness reported it.
            if let Some(model) = out
                .telemetry
                .model()
                .filter(|m| Some(*m) != lead.model.as_deref())
            {
                lead.resolved = Some(model.to_owned());
            }
            let built = report::build(&out.answer, &summary.listed, &summary.seen);
            let tokens = out.telemetry.token_counts();
            if out.answer.trim().is_empty() {
                ("failed", Some(Failure::Empty), None, tokens)
            } else {
                ("complete", None, Some(built), tokens)
            }
        }
        Err(e) => {
            // Runner errors are fixed sentences; scrub anyway before logging.
            let reason = crate::vault::scrub::scrub_owned(format!("{e:#}"));
            eprintln!("Research run {id} failed: {reason}");
            ("failed", Some(classify(&e)), None, (None, None))
        }
    };
    let mut calls = summary.calls.clone();
    calls.extend(egress_calls(&summary.egress));
    let calls = DbJson(&calls);
    let hosts = DbJson(audited_hosts(&summary.seen, &summary.egress));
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
            input_tokens=$10, output_tokens=$11, hosts=$12, egress_bytes=$13, lead=$14,
            finished_at=now()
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
    .bind(i64::try_from(summary.egress_bytes).unwrap_or(i64::MAX))
    .bind(DbJson(&lead))
    .execute(&app.db)
    .await?;
    Ok(())
}

/// The model that wrote it, and its text.
type Note<'a> = std::pin::Pin<Box<dyn Future<Output = Option<(String, String)>> + Send + 'a>>;

/// One short text by the lead research would use now, without tools or web:
/// its name and what it wrote, as JSON of `schema` if there is one, which its
/// harness then enforces. None when no lead can run or it fails.
///
/// Boxed: a check inside a turn asks for one, which is itself a small turn.
pub(crate) fn note<'a>(
    app: &'a App,
    login: &'a str,
    prompt: String,
    schema: Option<serde_json::Value>,
    patience: std::time::Duration,
) -> Note<'a> {
    Box::pin(written(app, login, prompt, schema, patience))
}

async fn written(
    app: &App,
    login: &str,
    prompt: String,
    schema: Option<serde_json::Value>,
    patience: std::time::Duration,
) -> Option<(String, String)> {
    let lead = match &schema {
        Some(_) => lead::formed(app, login).await,
        None => lead::dispatch(app, login).await,
    };
    let lead = lead.ok()?.ok()?;
    let lead = Lead {
        provider: lead.provider,
        model: lead.model,
        effort: lead.effort,
    };
    small(app, login, &lead, prompt, Vec::new(), schema, patience).await
}

/// One text by `lead` from a prompt and pictures alone, without tools or web.
pub(super) async fn small(
    app: &App,
    login: &str,
    lead: &Lead,
    prompt: String,
    pictures: Vec<String>,
    schema: Option<serde_json::Value>,
    patience: std::time::Duration,
) -> Option<(String, String)> {
    let opencode = match lead.provider.as_str() {
        "opencode" => Some(
            runner::opencode::Launch::new(app, login, None, lead.model.as_deref(), Some(patience))
                .await
                .ok()?,
        ),
        _ => None,
    };
    let job = Job {
        closing: false,
        bot_pr: false,
        // Without tools, in an empty folder, and it leaves no session behind.
        kind: "small".into(),
        provider: lead.provider.clone(),
        model: lead.model.clone(),
        effort: lead.effort.clone(),
        prompt,
        profile: connections::profile(app, login).await.ok()?,
        codex: app.cfg.codex.clone(),
        claude: app.cfg.claude.clone(),
        opencode,
        repo: Default::default(),
        worktree: Default::default(),
        inbox: None,
        background: None,
        marks: None,
        session: None,
        mixed: None,
        named_checks: None,
        verify: None,
        remote: None,
        packs: Vec::new(),
        timeout: Some(patience),
        research: None,
        lead_research: None,
        records: None,
        machines: None,
        verifying: false,
        browser: None,
        questions: None,
        commands: Default::default(),
        scope: Vec::new(),
        full: None,
        pictures,
        rules: None,
        author: None,
        test_files: None,
        schema,
    };
    let (progress, _) = mpsc::channel(1);
    let (_running, stop) = watch::channel(false);
    let readings = reserve::Readings::default();
    let result = runner::run(
        &job,
        runner::Phase::Direct,
        progress,
        readings.clone(),
        stop,
    )
    .await;
    let _ = readings.flush(app, login, &lead.provider).await;
    let answer = result
        .inspect_err(|e| {
            let reason = crate::vault::scrub::scrub_owned(format!("{e:#}"));
            eprintln!("A small turn failed: {reason}");
        })
        .ok()?
        .answer;
    let name = lead.model.as_ref().unwrap_or(&lead.provider);
    Some((name.clone(), answer))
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
    fn egress_audit_names_every_destination() {
        let hit = |host: &str, port, bytes| Hit {
            host: host.into(),
            port,
            bytes,
        };
        let egress = [
            hit("api.anthropic.com", 443, 9000),
            hit("example.com", 443, 600),
            hit("127.0.0.1", 41234, 300),
            hit("example.com", 80, 10),
        ];
        assert_eq!(
            audited_hosts(&[], &egress),
            ["api.anthropic.com", "example.com", "127.0.0.1:41234"]
        );
        let rows: Vec<Call> = egress_calls(&egress).collect();
        assert_eq!(rows[2].target, "127.0.0.1:41234");
        assert_eq!(rows[0].bytes, Some(9000));
        assert!(rows.iter().all(|c| c.tool == "egress" && c.status == "ok"));
        let seen = [report::Seen {
            url: "https://blog.rust-lang.org/a".into(),
            title: String::new(),
            read: true,
        }];
        assert_eq!(audited_hosts(&seen, &[]), ["blog.rust-lang.org"]);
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
