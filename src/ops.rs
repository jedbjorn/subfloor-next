//! Server DevOps uses the ordinary model queue. Its only workspace is a
//! fresh, tool-free snapshot. Never bind a server turn to a borrowed project.
use crate::{
    Api, App, api,
    auth::{LOCAL, Operator},
    bad, checkin, conflict, connections, denied,
    environments::operations,
    history, jobs, missing, models, research,
    runner::Job,
};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Extension, Query, State},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json as DbJson;
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/ops", get(read))
        .route("/api/ops/runs", post(submit))
}

#[derive(Deserialize, Serialize, sqlx::FromRow, PartialEq)]
#[serde(deny_unknown_fields)]
struct Choice {
    provider: String,
    model: Option<String>,
    effort: Option<String>,
}

impl Choice {
    fn resolve(app: &App, selected: Option<Self>) -> Self {
        let mut choice = selected.unwrap_or_else(|| Self {
            provider: "codex".into(),
            model: None,
            effort: None,
        });
        if choice.provider == "codex" {
            choice.model = choice.model.or_else(|| app.cfg.model.clone());
            choice.effort = choice.effort.or_else(|| app.cfg.effort.clone());
        }
        choice
    }

    fn validate(&self) -> Api<()> {
        if !matches!(self.provider.as_str(), "codex" | "claude") {
            return Err(bad("Choose Codex or Claude for DevOps."));
        }
        models::validate_lead(
            &self.provider,
            self.model.as_deref(),
            self.effort.as_deref(),
        )
    }
}

#[derive(Deserialize)]
struct Page {
    conversation_id: Option<Uuid>,
    before: Option<Uuid>,
}

async fn read(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Query(page): Query<Page>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let saved = sqlx::query_scalar::<_, Option<DbJson<Choice>>>(
        "SELECT ops_choice FROM operators WHERE login=$1",
    )
    .bind(LOCAL)
    .fetch_one(&app.db)
    .await?;
    let choice = Choice::resolve(&app, saved.map(|s| s.0));
    let chats = sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT id,to_jsonb(chat) FROM (
            SELECT id,role,title,updated_at FROM conversations
            WHERE owner_login=$1 AND role='OPS' AND project_id IS NULL
            ORDER BY id IS NOT DISTINCT FROM $2 DESC,updated_at DESC,id DESC LIMIT 500
        ) chat ORDER BY updated_at DESC,id DESC",
    )
    .bind(LOCAL)
    .bind(page.conversation_id)
    .fetch_all(&app.db)
    .await?;
    if let Some(cid) = page.conversation_id
        && !chats.iter().any(|(id, _)| *id == cid)
    {
        return Err(missing());
    }
    let cid = page
        .conversation_id
        .or_else(|| chats.first().map(|(id, _)| *id));
    let conversations: Vec<_> = chats.into_iter().map(|(_, chat)| chat).collect();
    let turns = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(turn) FROM (
            SELECT r.id,r.conversation_id,q.request_id,r.status,r.progress,r.cancel_requested,
                   r.created_at,r.finished_at,r.prompt,r.answer,r.kind,r.provider,r.model,r.effort,r.skills,r.context_stats,
                   CASE WHEN r.question IS NOT NULL THEN
                       (SELECT question FROM check_in WHERE id=r.id AND owner_login=$2) END AS question
            FROM runs r JOIN ops_requests q ON q.run_id=r.id
            JOIN conversations c ON c.id=r.conversation_id
            WHERE c.id=$1 AND c.owner_login=$2 AND c.role='OPS' AND c.project_id IS NULL
              AND ($3::uuid IS NULL OR (r.created_at,r.id)<(
                  SELECT created_at,id FROM runs WHERE conversation_id=$1 AND id=$3))
            ORDER BY r.created_at DESC,r.id DESC LIMIT 50
        ) turn ORDER BY created_at,id",
    )
    .bind(cid)
    .bind(LOCAL)
    .bind(page.before)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        json!({"choice":choice,"conversations":conversations,"conversation_id":cid,"turns":turns}),
    ))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    request_id: Uuid,
    conversation_id: Option<Uuid>,
    prompt: String,
    choice: Option<Choice>,
    expected_choice: Option<Choice>,
    expected_default: Option<Choice>,
    #[serde(default)]
    save_choice: bool,
}

async fn submit(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Json(turn): Json<Turn>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    if turn.request_id.is_nil() || (turn.save_choice && turn.choice.is_none()) {
        return Err(bad(
            "Supply a request ID and choose a lead before saving a default.",
        ));
    }
    let prompt = api::text(&turn.prompt, 32768)?;
    let payload = serde_json::to_vec(&turn).expect("serializable DevOps assignment");
    let mut tx = app.db.begin().await?;
    // One owner row serializes this private request namespace and its default.
    // Recover retries before consulting mutable model or conversation state.
    let saved = sqlx::query_scalar::<_, Option<DbJson<Choice>>>(
        "SELECT ops_choice FROM operators WHERE login=$1 FOR UPDATE",
    )
    .bind(LOCAL)
    .fetch_one(&mut *tx)
    .await?;
    if let Some((id, cid, same)) = sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        "SELECT r.id,c.id,q.payload_hash=sha256($2) FROM ops_requests q
         JOIN runs r ON r.id=q.run_id JOIN conversations c ON c.id=r.conversation_id
         WHERE q.request_id=$1 AND c.owner_login=$3 AND c.role='OPS' AND c.project_id IS NULL",
    )
    .bind(turn.request_id)
    .bind(&payload)
    .bind(LOCAL)
    .fetch_optional(&mut *tx)
    .await?
    {
        if !same {
            return Err(conflict(
                "This request ID was already used for a different assignment.",
            ));
        }
        return Ok(Json(json!({"id":id,"conversation_id":cid})));
    }
    let default = Choice::resolve(&app, saved.map(|s| s.0));
    if turn
        .expected_default
        .is_some_and(|expected| expected != default)
    {
        return Err(conflict(
            "The DevOps default changed. Check the lead before sending again.",
        ));
    }
    let (cid, current) = if let Some(cid) = turn.conversation_id {
        sqlx::query(
            "UPDATE conversations SET updated_at=now()
            WHERE id=$1 AND owner_login=$2 AND role='OPS' AND project_id IS NULL RETURNING id",
        )
        .bind(cid)
        .bind(LOCAL)
        .fetch_one(&mut *tx)
        .await?;
        let previous = sqlx::query_as::<_, Choice>(
            "SELECT provider,model,effort FROM runs WHERE conversation_id=$1
             ORDER BY created_at DESC,id DESC LIMIT 1",
        )
        .bind(cid)
        .fetch_one(&mut *tx)
        .await?;
        (cid, previous)
    } else {
        let title: String = prompt.lines().next().unwrap().chars().take(78).collect();
        let cid = sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO conversations(owner_login,role,title) VALUES($1,'OPS',$2) RETURNING id",
        )
        .bind(LOCAL)
        .bind(title)
        .fetch_one(&mut *tx)
        .await?;
        (cid, default)
    };
    if turn
        .expected_choice
        .is_some_and(|expected| expected != current)
    {
        return Err(conflict(
            "The DevOps lead changed. Check the chat before sending again.",
        ));
    }
    let custom = turn.choice.is_some();
    let choice = if let Some(choice) = turn.choice {
        if turn.save_choice {
            sqlx::query("UPDATE operators SET ops_choice=$2 WHERE login=$1")
                .bind(LOCAL)
                .bind(DbJson(&choice))
                .execute(&mut *tx)
                .await?;
        }
        Choice::resolve(&app, Some(choice))
    } else {
        current
    };
    choice.validate()?;
    let id = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,skills,workload,provider,model,effort,model_override)
         VALUES($1,'ask',$2,'','',ARRAY['manage-fleet'],'question',$3,$4,$5,$6) RETURNING id",
    )
    .bind(cid).bind(prompt).bind(choice.provider).bind(choice.model).bind(choice.effort).bind(custom)
    .fetch_one(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO ops_requests(request_id,payload_hash,run_id) VALUES($1,sha256($2),$3)",
    )
    .bind(turn.request_id)
    .bind(payload)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    app.private_changed(LOCAL);
    Ok(Json(json!({"id":id,"conversation_id":cid})))
}

#[derive(sqlx::FromRow)]
struct Assignment {
    conversation_id: Uuid,
    prompt: String,
    budget: i32,
    #[sqlx(flatten)]
    lead: Choice,
}

pub(crate) async fn execute(app: &App, id: Uuid, mut stop: watch::Receiver<bool>) -> Result<()> {
    let a = sqlx::query_as::<_, Assignment>(
        "SELECT c.id AS conversation_id,r.prompt,r.provider,r.model,r.effort,o.history_kib*1024 AS budget
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN ops_requests q ON q.run_id=r.id JOIN operators o ON o.login=c.owner_login
         WHERE r.id=$1 AND c.role='OPS' AND c.project_id IS NULL AND c.owner_login=$2
           AND r.kind='ask' AND r.provider IN ('codex','claude') AND r.setup_grant IS NULL",
    )
    .bind(id).bind(LOCAL).fetch_one(&app.db).await?;
    let profile = connections::profile(app, LOCAL).await?;
    if connections::provider_status(app, &a.lead.provider, profile.as_deref()).await != "connected"
    {
        // Keep the original goal available when the owner returns after login.
        let receipt = operations::Receipt {
            blocked: true,
            answer: format!(
                "No operation ran. Connect {} on this server in Settings → Connections, then ask DevOps to continue here.",
                a.lead.provider
            ),
        };
        return finish(app, id, receipt).await;
    }
    let (history, mut stats) = history::replay(app, id, a.conversation_id, a.budget).await?;
    let context = operations::snapshot(app, id).await?;
    let docs = crate::doc_context::prepare(app, id, "OPS", &a.prompt).await?;
    let mut skills = vec!["manage-fleet".to_owned()];
    if let Some(guide) = &docs {
        guide.record(&mut stats, &mut skills);
    }
    let prompt = format!(
        "Subfloor. Role OPS. You are the server owner's DevOps agent. Only the host acts on your final proposal.\n{fleet}\n{guide}{advice}{research}{question}\nEarlier exchanges in this DevOps chat\n{history}{docs}\n{inventory}\nCurrent operator request:\n{request}",
        fleet = include_str!("../skills/manage-fleet/SKILL.md"),
        guide = jobs::communication(),
        advice = jobs::SETUP_ADVICE,
        research = research::tool::guidance("OPS", "ops", &a.lead.provider),
        question = checkin::GUIDANCE,
        docs = docs.map(|guide| guide.text).unwrap_or_default(),
        inventory = context.prompt(),
        request = a.prompt
    );
    sqlx::query(
        "UPDATE runs SET context_stats=$2,skills=$3,progress='Reviewing dev machines and requests'
        WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
    )
    .bind(id)
    .bind(stats)
    .bind(skills)
    .fetch_one(&app.db)
    .await?;
    app.private_changed(LOCAL);
    // Keep DevOps isolated from projects, native sessions, delegation and
    // steering. Codex, Claude Code and OpenCode can request a public guide
    // or research from the host.
    let lead_research = research::tool::eligible("OPS", "ops", &a.lead.provider).then(|| {
        research::tool::Grant::new(app, LOCAL, id, a.conversation_id, None, &a.lead.provider)
    });
    let job = Job {
        bot_pr: false,
        kind: "ops".into(),
        prompt,
        profile,
        provider: a.lead.provider,
        model: a.lead.model,
        effort: a.lead.effort,
        codex: app.cfg.codex.clone(),
        claude: app.cfg.claude.clone(),
        timeout: Duration::from_secs(app.cfg.timeout),
        repo: Default::default(),
        worktree: Default::default(),
        session: None,
        mixed: None,
        inbox: None,
        background: None,
        opencode: None,
        remote: None,
        verify: None,
        named_checks: None,
        packs: Vec::new(),
        research: None,
        lead_research,
        records: None,
    };
    let result = jobs::dispatch_operations(app, id, LOCAL, &job, &mut stop).await?;
    if let Err(e) = models::record(app, id, &result.telemetry, "lead", None).await {
        eprintln!("Failed to record usage for {id}: {e}");
    }
    let receipt = operations::apply(app, context, &result.answer, stop).await?;
    finish(app, id, receipt).await
}

async fn finish(app: &App, id: Uuid, receipt: operations::Receipt) -> Result<()> {
    let question = checkin::question(&receipt.answer);
    let (status, progress) = if question.is_some() {
        ("blocked", checkin::WAITING)
    } else if receipt.blocked {
        ("blocked", "Check the DevOps result before continuing.")
    } else {
        ("complete", "Answered")
    };
    sqlx::query(
        "UPDATE runs SET finished_at=now(),
        status=CASE WHEN cancel_requested THEN 'cancelled' ELSE $2 END,
        progress=CASE WHEN cancel_requested THEN 'Cancelled' ELSE $3 END,
        answer=CASE WHEN cancel_requested THEN answer ELSE $4 END,
        question=CASE WHEN NOT cancel_requested THEN $5 END
        WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .bind(status)
    .bind(progress)
    .bind(receipt.answer)
    .bind(question)
    .execute(&app.db)
    .await?;
    Ok(())
}
