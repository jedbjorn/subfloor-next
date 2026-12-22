//! What a chat shows above its composer, and what the scheduler sees of
//! queued and running compactions.
use super::*;
use crate::App;
use serde_json::{Value, json};
use uuid::Uuid;

/// A queued or running compaction as admission sees it.
#[derive(sqlx::FromRow)]
pub(crate) struct Admission {
    pub id: Uuid,
    pub status: String,
    pub created: i64,
    pub project_id: Option<Uuid>,
    pub mode: String,
    pub conversation_id: Uuid,
    pub role: String,
    pub provider: String,
    pub cause: String,
}

pub(crate) async fn admissions(app: &App) -> sqlx::Result<Vec<Admission>> {
    sqlx::query_as(
        "SELECT k.id,k.status,run_ms(k.created_at) AS created,c.project_id,coalesce(p.mode,'') AS mode,
            c.id AS conversation_id,c.role,k.provider,k.cause
         FROM chat_compactions k JOIN conversations c ON c.id=k.conversation_id
         LEFT JOIN projects p ON p.id=c.project_id
         WHERE k.status IN ('queued','running') ORDER BY k.created_at,k.id",
    )
    .fetch_all(&app.db)
    .await
}

/// The latest turn of a chat and whether its native session can be resumed:
/// the same test `history::prepare` applies before it resumes one.
pub(super) const LATEST: &str = "LEFT JOIN LATERAL (
        SELECT r.id,r.provider,r.model,r.created_at,r.finished_at,
            r.session_id IS NOT NULL AND r.answer<>'' AND r.status IN ('complete','verified','blocked','failed')
                AND r.kind IN ('ask','build','sprint') AS resumable
        FROM runs r WHERE r.conversation_id=c.id ORDER BY r.created_at DESC,r.id DESC LIMIT 1
    ) r ON true";

#[derive(sqlx::FromRow)]
struct Chat {
    role: String,
    provider: Option<String>,
    model: Option<String>,
    resumable: Option<bool>,
    last_message_at: Option<Value>,
    busy: bool,
    pending: Option<String>,
    context_tokens: Option<i64>,
    cached_tokens: Option<i64>,
    cache_write_tokens: Option<i64>,
    context_window: Option<i64>,
    measured_at: Option<Value>,
    model_activity_at: Option<Value>,
    reading_current: bool,
    burn: i64,
    compactions: Value,
    server_time: Value,
}

/// The chat's status line: when it last spoke, how large it is against its
/// compaction limit, what it has spent, its cache clock and compactions.
pub(super) async fn read(app: &App, conversation: Uuid) -> sqlx::Result<Value> {
    let chat = sqlx::query_as::<_, Chat>(&format!(
        "SELECT c.role,r.provider,r.model,r.resumable,
            to_jsonb(greatest(r.created_at,r.finished_at)) AS last_message_at,
            EXISTS(SELECT FROM runs a WHERE a.conversation_id=c.id AND a.status IN ('queued','running')) AS busy,
            (SELECT k.status FROM chat_compactions k WHERE k.conversation_id=c.id
                AND k.status IN ('queued','running')) AS pending,
            x.context_tokens,x.cached_tokens,x.cache_write_tokens,x.context_window,to_jsonb(x.measured_at) AS measured_at,
            to_jsonb(x.model_activity_at) AS model_activity_at,
            coalesce(x.provider=r.provider AND x.model=coalesce(r.model,''),false) AS reading_current,
            coalesce((SELECT sum(CASE WHEN coalesce(u.route->>'provider',t.provider)='codex'
                    THEN coalesce(u.input_tokens,0)+coalesce(u.output_tokens,0)
                    ELSE coalesce(u.input_tokens,0)+coalesce(u.cached_input_tokens,0)
                        +coalesce(u.cache_write_input_tokens,0)+coalesce(u.output_tokens,0) END)
                FROM model_usage u JOIN runs t ON t.id=u.run_id WHERE t.conversation_id=c.id),0)::bigint
            + coalesce((SELECT sum(CASE WHEN k.provider='codex'
                    THEN coalesce(k.input_tokens,0)+coalesce(k.output_tokens,0)
                    ELSE coalesce(k.input_tokens,0)+coalesce(k.cached_input_tokens,0)
                        +coalesce(k.cache_write_input_tokens,0)+coalesce(k.output_tokens,0) END)
                FROM chat_compactions k WHERE k.conversation_id=c.id),0)::bigint AS burn,
            coalesce((SELECT jsonb_agg(jsonb_build_object('id',k.id,'cause',k.cause,'status',k.status,
                    'tokens_before',k.tokens_before,'tokens_after',k.tokens_after,'detail',k.detail,
                    'run_id',k.run_id,'created_at',k.created_at,'finished_at',k.finished_at) ORDER BY k.created_at)
                FROM (SELECT * FROM chat_compactions k WHERE k.conversation_id=c.id
                    ORDER BY k.created_at DESC LIMIT 50) k),'[]'::jsonb) AS compactions,
            to_jsonb(now()) AS server_time
         FROM conversations c {LATEST}
         LEFT JOIN chat_context x ON x.conversation_id=c.id
         WHERE c.id=$1"
    ))
    .bind(conversation)
    .fetch_one(&app.db)
    .await?;
    let provider = chat.provider.clone().unwrap_or_default();
    // A reading from another model belongs to the session before a switch.
    let current = chat.reading_current;
    let tokens = chat.context_tokens.filter(|_| current);
    let window = chat
        .context_window
        .filter(|_| current)
        .or_else(|| window(&provider, chat.model.as_deref()));
    let session = chat.resumable.unwrap_or(false) && chat.role != "OPS";
    let supported = manual(&provider) && chat.role != "OPS";
    Ok(json!({
        "provider": chat.provider,
        "model": chat.model,
        "last_message_at": chat.last_message_at,
        "context_tokens": tokens,
        "cached_tokens": chat.cached_tokens.filter(|_| current),
        "cache_write_tokens": chat.cache_write_tokens.filter(|_| current),
        "context_window": window,
        "limit": limit(&provider, window),
        "measured_at": chat.measured_at.filter(|_| current),
        "model_activity_at": chat.model_activity_at.filter(|_| session),
        "burn": chat.burn,
        "cache_minutes": cache_minutes(&provider).filter(|_| session),
        "idle_minutes": idle_minutes(&provider).filter(|_| session),
        "idle_auto": IDLE_AUTO,
        "large": LARGE,
        "floor": FLOOR,
        "compact": {
            "supported": supported,
            "available": supported && session,
            "busy": chat.busy,
            "pending": chat.pending,
        },
        "compactions": chat.compactions,
        "server_time": chat.server_time,
    }))
}
