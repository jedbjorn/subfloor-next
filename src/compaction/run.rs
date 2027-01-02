//! Queueing and running compactions. Every decision is read from the
//! database, so a restart picks up exactly where the server stopped.
use super::status::LATEST;
use super::*;
use crate::{
    App,
    changes::{About, What},
    runner::{context, opencode},
    vault::detect,
};
use anyhow::{Context, Result};
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;

/// A compaction may take this long before the host stops it.
const TIME_LIMIT: Duration = Duration::from_secs(600);

/// The chats whose session can be compacted now: the latest turn answered on
/// a resumable session of a harness the host can ask, nothing queued or
/// running in the chat, and its reading taken on that same model.
const READY: &str = "FROM chat_context x JOIN conversations c ON c.id=x.conversation_id";
const READY_WHERE: &str = "r.resumable AND c.role<>'OPS' AND r.provider IN ('claude','codex','opencode')
    AND (c.auto_close OR (SELECT a.limited->>'choice' FROM runs a WHERE a.conversation_id=c.id AND a.live_drive IS NULL
         ORDER BY a.created_at DESC,a.id DESC LIMIT 1) IS DISTINCT FROM 'close')
    AND x.provider=r.provider AND x.model=coalesce(r.model,'')
    AND NOT EXISTS(SELECT FROM runs a WHERE a.conversation_id=c.id AND a.status IN ('queued','running'))";

/// Queue the compactions the host makes on its own: the between-turn
/// backstop for a chat that ended a turn at or above its limit without the
/// harness compacting, and, when [`IDLE_AUTO`], the idle compaction of a
/// large quiet chat inside its cache life, once a `minute`. Called by the
/// scheduler loop.
pub(crate) async fn sweep(app: &App, minute: bool) -> sqlx::Result<()> {
    let backstop = sqlx::query_scalar(&format!(
        "INSERT INTO chat_compactions(conversation_id,cause,provider,model,run_id,tokens_before)
         SELECT c.id,'automatic',r.provider,r.model,r.id,x.context_tokens {READY} {LATEST}
         WHERE {READY_WHERE}
           AND x.context_tokens >= $1
           AND x.measured_at > coalesce((SELECT max(k.finished_at) FROM chat_compactions k
               WHERE k.conversation_id=c.id AND k.status='done'),'-infinity')
           AND NOT EXISTS(SELECT FROM chat_compactions k WHERE k.conversation_id=c.id
               AND k.run_id=r.id AND k.cause='automatic')
         ON CONFLICT DO NOTHING RETURNING conversation_id"
    ))
    .bind(TRIGGER)
    .fetch_all(&app.db)
    .await?;
    for chat in backstop {
        app.changed_in(What::of(chat).on(About::Queue));
    }
    if IDLE_AUTO && minute {
        let idle = sqlx::query_scalar(&format!(
            "INSERT INTO chat_compactions(conversation_id,cause,provider,model,run_id,tokens_before,activity_at)
             SELECT c.id,'idle',r.provider,r.model,r.id,x.context_tokens,x.model_activity_at {READY} {LATEST}
             WHERE {READY_WHERE} AND r.provider IN ('claude','codex') AND x.context_tokens >= $1
               AND x.model_activity_at <= now() - make_interval(mins => CASE r.provider WHEN 'claude' THEN $2 ELSE $3 END)
               AND x.model_activity_at > now() - make_interval(mins => CASE r.provider WHEN 'claude' THEN $4 ELSE $5 END)
             ON CONFLICT DO NOTHING RETURNING conversation_id"
        ))
        .bind(LARGE)
        .bind(idle_minutes("claude").unwrap_or_default() as i32)
        .bind(idle_minutes("codex").unwrap_or_default() as i32)
        .bind(cache_minutes("claude").unwrap_or_default() as i32)
        .bind(cache_minutes("codex").unwrap_or_default() as i32)
        .fetch_all(&app.db)
        .await?;
        for chat in idle {
            app.changed_in(What::of(chat).on(About::Queue));
        }
    }
    Ok(())
}

/// Why the operator's Compact was refused, in a few words.
pub(super) enum Refused {
    Unsupported,
    NoSession,
    Busy,
    Pending,
    Small,
}

impl Refused {
    pub(super) fn text(&self) -> &'static str {
        match self {
            Self::Unsupported => "This chat's model can't be compacted from here.",
            Self::NoSession => "This chat has no saved session to compact yet.",
            Self::Busy => "Compact when this turn finishes.",
            Self::Pending => "A compaction is already on its way.",
            Self::Small => "Compact helps once a chat passes 100k tokens.",
        }
    }
}

/// The operator's Compact: one manual compaction, queued like a turn.
pub(super) async fn request(
    app: &App,
    conversation: Uuid,
    login: &str,
) -> sqlx::Result<Result<Uuid, Refused>> {
    let chat = sqlx::query_as::<_, (String, Option<String>, Option<String>, Option<Uuid>, bool, bool, bool, Option<i64>)>(
        &format!(
            "SELECT c.role,r.provider,r.model,r.id,coalesce(r.resumable,false),
                EXISTS(SELECT FROM runs a WHERE a.conversation_id=c.id AND a.status IN ('queued','running')),
                EXISTS(SELECT FROM chat_compactions k WHERE k.conversation_id=c.id AND k.status IN ('queued','running')),
                (SELECT x.context_tokens FROM chat_context x WHERE x.conversation_id=c.id
                    AND x.provider=r.provider AND x.model=coalesce(r.model,''))
             FROM conversations c {LATEST} WHERE c.id=$1"
        ),
    )
    .bind(conversation)
    .fetch_one(&app.db)
    .await?;
    let (role, provider, model, run, resumable, busy, pending, tokens) = chat;
    let provider = provider.unwrap_or_default();
    if role == "OPS" || !manual(&provider) {
        return Ok(Err(Refused::Unsupported));
    }
    if pending {
        return Ok(Err(Refused::Pending));
    }
    if busy {
        return Ok(Err(Refused::Busy));
    }
    if !resumable {
        return Ok(Err(Refused::NoSession));
    }
    if tokens.is_some_and(|t| t < FLOOR) {
        return Ok(Err(Refused::Small));
    }
    let id = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO chat_compactions(conversation_id,cause,provider,model,run_id,requested_by,tokens_before)
         VALUES($1,'manual',$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(conversation)
    .bind(&provider)
    .bind(model)
    .bind(run)
    .bind(login)
    .bind(tokens)
    .fetch_optional(&app.db)
    .await?;
    Ok(id.ok_or(Refused::Pending))
}

#[derive(sqlx::FromRow)]
struct Job {
    conversation_id: Uuid,
    project_id: Option<Uuid>,
    owner_login: String,
    cause: String,
    provider: String,
    activity_at_current: bool,
    inside_cache: bool,
    latest: Option<Uuid>,
    latest_provider: Option<String>,
    latest_model: Option<String>,
    resumable: bool,
    session_id: Option<Uuid>,
    project_path: Option<String>,
    context_tokens: Option<i64>,
}

/// Claim a queued compaction. Never while a turn of its chat runs.
pub(crate) async fn claim(app: &App, id: Uuid) -> sqlx::Result<bool> {
    let claimed = sqlx::query(
        "UPDATE chat_compactions k SET status='running',started_at=now() WHERE k.id=$1 AND k.status='queued'
           AND NOT EXISTS(SELECT FROM runs a WHERE a.conversation_id=k.conversation_id AND a.status='running')
           AND NOT EXISTS(SELECT FROM chat_closings n WHERE n.conversation_id=k.conversation_id AND n.status='running')",
    )
    .bind(id)
    .execute(&app.db)
    .await?
    .rows_affected()
        == 1;
    if claimed {
        notify(app, id).await;
    }
    Ok(claimed)
}

/// Run one claimed compaction to its end and record it.
pub(crate) async fn execute(app: &App, id: Uuid, stop: watch::Receiver<bool>) {
    // Every scan point of the compaction, its errors included, knows the
    // chat's latest run, as a turn's do (`crate::vault::detect`).
    let run =
        sqlx::query_scalar::<_, Option<Uuid>>("SELECT run_id FROM chat_compactions WHERE id=$1")
            .bind(id)
            .fetch_optional(&app.db)
            .await
            .ok()
            .flatten()
            .flatten();
    let scope = run.map(detect::Scope::run).unwrap_or_default();
    detect::within(scope, compact(app, id, stop)).await;
    notify(app, id).await;
}

async fn compact(app: &App, id: Uuid, mut stop: watch::Receiver<bool>) {
    let outcome = tokio::select! {
        biased;
        _ = stop.wait_for(|s| *s) => Err(anyhow::anyhow!("The server stopped during the compaction. Your next message continues the chat.")),
        result = attempt(app, id) => result,
    };
    if let Err(error) = outcome {
        let text = format!("{error:#}").replace('\0', "");
        let detail: String =
            detect::scrub_owned(detect::At::new("error", detect::Direction::Host), text)
                .chars()
                .take(300)
                .collect();
        if let Err(e) = interrupted(app, id, &detail).await {
            eprintln!("Could not record compaction {id}: {e}");
        }
    }
}

async fn notify(app: &App, id: Uuid) {
    let chat = sqlx::query_scalar("SELECT conversation_id FROM chat_compactions WHERE id=$1")
        .bind(id)
        .fetch_optional(&app.db)
        .await;
    if let Ok(Some(chat)) = chat {
        app.changed_in(What::of(chat).on(About::Queue));
    }
}

/// A compaction that ended without the harness's own verdict may still have
/// compacted: the chat's next turn re-grounds to be safe.
async fn interrupted(app: &App, id: Uuid, detail: &str) -> sqlx::Result<()> {
    sqlx::query(
        "WITH stopped AS (
            UPDATE chat_compactions SET status='failed',detail=left($2,300),finished_at=now()
            WHERE id=$1 AND status IN ('queued','running') RETURNING run_id,started_at
        ) UPDATE runs SET native_compacted=true
          WHERE id IN (SELECT run_id FROM stopped WHERE started_at IS NOT NULL)",
    )
    .bind(id)
    .bind(detail)
    .execute(&app.db)
    .await?;
    Ok(())
}

async fn settle(app: &App, id: Uuid, status: &str, detail: &str) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE chat_compactions SET status=$2,detail=left($3,300),finished_at=now()
         WHERE id=$1 AND status IN ('queued','running')",
    )
    .bind(id)
    .bind(status)
    .bind(detail)
    .execute(&app.db)
    .await?;
    Ok(())
}

async fn attempt(app: &App, id: Uuid) -> Result<()> {
    let job = sqlx::query_as::<_, Job>(&format!(
        "SELECT k.conversation_id,c.project_id,c.owner_login,k.cause,k.provider,
            x.model_activity_at IS NOT DISTINCT FROM k.activity_at AS activity_at_current,
            coalesce(x.model_activity_at > now() - make_interval(mins => $2::int * (k.provider='claude')::int
                + $3::int * (k.provider='codex')::int),false) AS inside_cache,
            r.id AS latest,r.provider AS latest_provider,r.model AS latest_model,coalesce(r.resumable,false) AS resumable,
            r.session_id,p.path AS project_path,
            CASE WHEN x.provider=r.provider AND x.model=coalesce(r.model,'') THEN x.context_tokens END AS context_tokens
         FROM chat_compactions k JOIN conversations c ON c.id=k.conversation_id
         LEFT JOIN projects p ON p.id=c.project_id {LATEST}
         LEFT JOIN chat_context x ON x.conversation_id=c.id
         WHERE k.id=$1 AND k.status='running'"
    ))
    .bind(id)
    .bind(cache_minutes("claude").unwrap_or_default() as i32)
    .bind(cache_minutes("codex").unwrap_or_default() as i32)
    .fetch_optional(&app.db)
    .await?
    .context("The compaction was withdrawn.")?;
    let skip = |why: &'static str| async move { settle(app, id, "skipped", why).await };
    let engine = job.cause != "manual";
    if !job.resumable || job.latest_provider.as_deref() != Some(job.provider.as_str()) {
        skip("The chat has no session on this model to compact.").await?;
        return Ok(());
    }
    if job.cause == "idle" && !job.activity_at_current {
        skip("The chat was used again.").await?;
        return Ok(());
    }
    if job.cause == "idle" && !job.inside_cache {
        skip("The cache had expired, so compacting would cost a full uncached read.").await?;
        return Ok(());
    }
    if engine && job.context_tokens.is_none_or(|t| t < FLOOR) {
        skip("The chat is too small to be worth compacting.").await?;
        return Ok(());
    }
    let session = job.session_id.context("The chat has no saved session.")?;
    crate::worktrees::open(app, job.conversation_id).await?;
    // The directory the session ran in: the chat's worktree, or the project
    // checkout for a read-only chat that never needed one.
    let tree = app
        .cfg
        .state
        .join("worktrees")
        .join(job.conversation_id.to_string());
    let cwd = if tree.try_exists()? {
        tree
    } else {
        let path = job
            .project_path
            .context("The project checkout is unavailable.")?;
        tokio::fs::canonicalize(path)
            .await
            .context("Project directory unavailable")?
    };
    let profile = crate::connections::profile(app, &job.owner_login).await?;
    let model = job.latest_model.as_deref();
    let opencode = if job.provider == "opencode" {
        let (login, project) = (&job.owner_login, job.project_id);
        Some(opencode::Launch::new(app, login, project, model, Some(TIME_LIMIT)).await?)
    } else {
        None
    };
    let spec = context::Compaction {
        opencode,
        executable: if job.provider == "codex" {
            app.cfg.codex.clone()
        } else {
            app.cfg.claude.clone()
        },
        provider: job.provider.clone(),
        cwd,
        profile,
        session,
        model: job.latest_model.clone(),
        before: job.context_tokens,
    };
    sqlx::query("UPDATE chat_compactions SET run_id=$2 WHERE id=$1")
        .bind(id)
        .bind(job.latest)
        .execute(&app.db)
        .await?;
    // Its next turn reads the project rules again, whatever becomes of this.
    crate::rules::forget(&app.db, session).await?;
    let done = {
        // An update of this CLI waits until the compaction is over.
        let _cli = crate::scheduler::cli(&job.provider).read().await;
        tokio::time::timeout(TIME_LIMIT, context::compact(&spec))
            .await
            .context("The compaction ran past 10 minutes and was stopped.")??
    };
    if let Some(window) = done.window {
        learn(&job.provider, job.latest_model.as_deref(), window);
    }
    let [input, cached, cache_write, output] = done.usage.spent();
    let mut tx = app.db.begin().await?;
    let status = if done.refused.is_some() {
        "failed"
    } else {
        "done"
    };
    sqlx::query(
        "UPDATE chat_compactions SET status=$2,detail=left($3,300),finished_at=now(),
            tokens_before=coalesce($4,tokens_before),tokens_after=$5,input_tokens=$6,cached_input_tokens=$7,
            cache_write_input_tokens=$8,output_tokens=$9
         WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .bind(status)
    .bind(done.refused.as_deref().unwrap_or_default())
    .bind(done.before)
    .bind(done.after)
    .bind(input)
    .bind(cached)
    .bind(cache_write)
    .bind(output)
    .execute(&mut *tx)
    .await?;
    if done.refused.is_none() {
        // The next turn resumes the same session, re-sends the procedures it
        // loaded and gets the re-ground line (`history::prepare`).
        sqlx::query("UPDATE runs SET native_compacted=true WHERE id=$1")
            .bind(job.latest)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE chat_context SET context_tokens=$2,cached_tokens=NULL,cache_write_tokens=NULL,
                context_window=coalesce($3,context_window),measured_at=now(),model_activity_at=now()
             WHERE conversation_id=$1",
        )
        .bind(job.conversation_id)
        .bind(done.after)
        .bind(done.window)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// After a restart: a compaction that was running is reported as stopped,
/// and its chat's next turn re-grounds in case it did compact. Queued ones
/// stay queued and are judged again when they start.
pub(crate) async fn recover(app: &App) -> sqlx::Result<()> {
    sqlx::query(
        "WITH stopped AS (
            UPDATE chat_compactions SET status='failed',finished_at=now(),
                detail='The server stopped during the compaction. Your next message continues the chat.'
            WHERE status='running' RETURNING run_id
        ) UPDATE runs SET native_compacted=true WHERE id IN (SELECT run_id FROM stopped)",
    )
    .execute(&app.db)
    .await?;
    for (provider, model, size) in sqlx::query_as::<_, (String, String, i64)>(
        "SELECT provider,model,context_window FROM context_windows",
    )
    .fetch_all(&app.db)
    .await?
    {
        learn(&provider, Some(&model), size);
    }
    Ok(())
}
