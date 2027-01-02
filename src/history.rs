//! Only a clean handoff replays stored exchanges. Ordinary follow-ups use
//! the harness's exact native session and send only the new request.
use crate::App;
use serde_json::{Value, json};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(FromRow)]
struct Exchange {
    prompt: String,
    answer: String,
    total: i64,
    full_size: i64,
}
fn excerpt(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    const GAP: &str = " […] ";
    let keep = limit.saturating_sub(GAP.len());
    let prefix = text.floor_char_boundary(keep / 2);
    let tail = text.ceil_char_boundary(text.len() - (keep - keep / 2));
    format!("{}{}{}", &text[..prefix], GAP, &text[tail..])
}

fn projection(items: &[Exchange], budget: usize) -> (String, Value) {
    let total = items.first().map_or(0, |t| t.total as usize);
    let mut out = String::new();
    let bytes: i64 = items.iter().map(|t| t.full_size).sum();
    let compress = bytes > budget as i64 || total > items.len();
    let mut available = if compress { budget * 2 / 3 } else { budget };
    let mut full = 0;
    let mut recent = Vec::new();
    for item in items {
        let needed = item.full_size as usize;
        if available < needed {
            break;
        }
        recent.push(format!(
            "Operator: {}\nAgent: {}\n",
            item.prompt, item.answer
        ));
        available -= needed;
        full += 1;
    }
    let older = &items[full..];
    if !older.is_empty() {
        out.push_str(&format!("Auto-compacted history. {} earlier exchanges are excerpted or omitted. Preserve the person's latest direction.\n",total-full));
        let per_item =
            (budget - out.len() - recent.iter().map(String::len).sum::<usize>() - 96) / older.len();
        for entry in older.iter().rev() {
            let room = per_item.saturating_sub(24);
            let question = excerpt(&entry.prompt, room / 2);
            let answer = excerpt(&entry.answer, room - question.len());
            out.push_str(&format!("Operator: {question}\nAgent: {answer}\n"));
        }
    }
    for text in recent.iter().rev() {
        out.push_str(text)
    }
    let stats = json!({"turns":total,"compacted":total-full,"bytes":out.len(),"budget":budget,
        "omitted":total-items.len()});
    (out, stats)
}

/// A cache boundary, not a harness error category. Switches are excluded
/// from the follow-up rate. Keep in step with 0170 and analytics.sql.
#[derive(Clone, Copy, PartialEq, Debug, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub(crate) enum Reason {
    New,
    Continued,
    Membership,
    ModelSwitch,
    LimitContinue,
    LimitFallback,
    Unavailable,
    IndependentSteps,
    Compaction,
    SessionGone,
    OpencodeScope,
}

#[derive(Debug)]
pub(crate) struct SessionGone;

impl std::fmt::Display for SessionGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The harness could not find this session.")
    }
}
impl std::error::Error for SessionGone {}

pub(crate) fn gone(error: &anyhow::Error) -> bool {
    error.is::<SessionGone>()
        || error.chain().any(|e| {
            e.to_string()
                == "This chat's OpenCode session is gone. Start a new chat or switch models."
        })
}

/// The chat's one pointer, shared with the compaction scheduler and status.
/// A launch without a report cannot displace it. Cancellation can bypass
/// delivery::finish: recover a single DEV thread from the steps in that case.
/// Independent steps and a proven missing session are barriers, not holes.
/// A release's live drive is REV's own and never the chat's.
pub(crate) const fn latest() -> &'static str {
    "LEFT JOIN LATERAL (
        SELECT t.id,t.created_at,t.finished_at,t.provider,t.model,t.kind,t.worktree,t.session_parts,
            coalesce(t.context_stats->'codex_presets',
                jsonb_path_query_array(t.mixed_helpers,'$.choices[*].workload'),'[]') AS codex_presets,
            coalesce((t.context_stats->>'turns')::bigint,0) AS turns,
            t.session_decisions,t.native_compacted OR coalesce(dev.compacted,false) AS native_compacted,
            coalesce(t.session_id,t.live_session,dev.session_id) AS session_id,
            coalesce(t.session_id,t.live_session,dev.session_id) IS NOT NULL AND access.ok AS resumable,
            t.session_reason='session_gone' AS gone,
            CASE WHEN t.setup_grant IS NOT NULL AND (t.setup_taken OR coalesce((t.context_stats->>'receipt')::int,0)>0)
                THEN t.answer END AS setup_receipt
        FROM runs t
        LEFT JOIN LATERAL (
            SELECT CASE WHEN count(DISTINCT s.session_id)=1 AND bool_or(s.step='develop')
                    AND NOT bool_or(s.step='unit') THEN (array_agg(s.session_id))[1] END AS session_id,
                (array_agg(s.native_compacted ORDER BY s.created_at DESC,s.id DESC))[1] AS compacted,
                count(*)>0 AS reported
            FROM runs s WHERE t.delivery IS NOT NULL AND t.session_id IS NULL
              AND s.parent_run=t.id AND s.step IN ('develop','unit','repair') AND s.session_id IS NOT NULL
        ) dev ON true
        CROSS JOIN LATERAL (SELECT EXISTS(
            SELECT FROM members m WHERE m.project_id=c.project_id AND m.login=c.owner_login AND
            CASE WHEN t.session_scope LIKE 'v2:%' THEN
                t.session_scope='v2:'||md5(c.owner_login)||'/'||md5(m.grant_id::text)
            WHEN c.role='ADM' THEN m.grant_id=t.setup_grant OR split_part(t.session_scope,'/',2)=md5(m.grant_id::text)
            ELSE t.created_at>=m.session_since END
        ) AS ok) access
        WHERE t.conversation_id=c.id AND t.live_drive IS NULL AND (c.role='OPS' OR t.session_id IS NOT NULL OR t.live_session IS NOT NULL
            OR (t.status NOT IN ('running','queued') AND (dev.reported OR t.session_reason='session_gone')))
        ORDER BY t.created_at DESC,t.id DESC LIMIT 1
    ) r ON true"
}

#[derive(FromRow, Default)]
struct Prior {
    id: Option<Uuid>,
    provider: Option<String>,
    model: Option<String>,
    session_id: Option<Uuid>,
    resumable: Option<bool>,
    gone: Option<bool>,
    kind: Option<String>,
    moved: Option<bool>,
    turns: Option<i64>,
    session_decisions: Option<Vec<Uuid>>,
    session_parts: Option<Value>,
    codex_presets: Option<Value>,
    native_compacted: Option<bool>,
    compaction: Option<Uuid>,
    setup_receipt: Option<String>,
    stopped: Vec<String>,
    /// A release's live drives, which had their own session.
    drives: Vec<String>,
    resume: Option<String>,
    route_reason: Option<String>,
}

pub(crate) struct Identity<'a> {
    pub provider: &'a str,
    pub model: Option<&'a str>,
    pub kind: &'a str,
    pub folder: &'a str,
}

impl Prior {
    fn reason(&self, now: &Identity<'_>, run: Uuid) -> Reason {
        use Reason::*;
        if self.id != Some(run) {
            match (self.resume.as_deref(), self.route_reason.as_deref()) {
                (Some("switch"), Some(crate::delivery::limits::BY_YOU)) => return LimitContinue,
                (Some("switch"), _) => return Unavailable,
                (Some("limit"), Some(crate::delivery::limits::AFTER_LIMIT)) => {
                    return LimitFallback;
                }
                _ => {}
            }
        }
        if self.id.is_none() {
            return New;
        }
        if self.session_id.is_none() {
            return if self.gone == Some(true) {
                SessionGone
            } else {
                IndependentSteps
            };
        }
        if self.resumable != Some(true) {
            return Membership;
        }
        if self.provider.as_deref() != Some(now.provider) || self.model.as_deref() != now.model {
            return match self.route_reason.as_deref() {
                Some(why) if why.contains(" is not available. Using ") => Unavailable,
                Some(why) if why.contains("% usage or more. Using ") => LimitFallback,
                _ => ModelSwitch,
            };
        }
        if now.provider == "opencode"
            && (self.kind.as_deref() != Some(now.kind)
                || self
                    .session_parts
                    .as_ref()
                    .map_or(self.moved == Some(true), |p| p["folder"] != now.folder))
        {
            return OpencodeScope;
        }
        if self.compaction.is_some() {
            Compaction
        } else {
            Continued
        }
    }
}

pub(crate) struct Handoff {
    pub session: Option<Uuid>,
    pub text: String,
    pub decisions: Vec<Uuid>,
    pub stats: Value,
    pub budget: i32,
    pub compacted: bool,
    pub parts: Option<Value>,
    pub reason: Reason,
    pub compaction: Option<Uuid>,
}

pub(crate) async fn replay(
    app: &App,
    run: Uuid,
    conversation: Uuid,
    budget: i32,
) -> sqlx::Result<(String, Value)> {
    // Compute sizes in Postgres. Keep recent messages intact and fetch
    // only bounded excerpts for older oversized exchanges. Preserve the
    // initial objective even when the thread exceeds the history budget.
    let items = sqlx::query_as::<_, Exchange>(include_str!("history.sql"))
        .bind(conversation)
        .bind(run)
        .bind(budget)
        .fetch_all(&app.db)
        .await?;
    Ok(projection(&items, budget as usize))
}

pub(crate) async fn prepare(
    app: &App,
    run: Uuid,
    conversation: Uuid,
    now: Identity<'_>,
    gone: bool,
) -> sqlx::Result<Handoff> {
    let previous = sqlx::query_as::<_, Prior>(&format!(
        "SELECT r.*,me.resume,me.route_reason,r.worktree IS DISTINCT FROM me.worktree AS moved,
            (SELECT k.id FROM chat_compactions k WHERE r.native_compacted AND k.run_id=r.id AND k.status='done'
                ORDER BY k.created_at DESC LIMIT 1) AS compaction,
            ARRAY(SELECT CASE WHEN s.limited->>'choice'='close'
                        THEN 'The previous turn was paused at a usage limit.'
                        ELSE 'The previous turn was stopped.' END ||
                    ' Files may be half edited. Check before continuing.' ||
                    CASE WHEN s.began OR s.session_id IS NOT NULL OR s.delivery IS NOT NULL AND s.answer<>''
                       THEN '' WHEN s.limited->>'choice'='close' THEN E'\\nPaused request (reference only): '||s.prompt
                       ELSE E'\\nStopped request (reference only): '||s.prompt END FROM runs s
                WHERE s.conversation_id=c.id AND s.id<>me.id AND (s.created_at,s.id)>=(r.created_at,r.id) AND s.live_drive IS NULL
                  AND (s.status IN ('failed','cancelled') OR (s.status='blocked' AND (s.delivery IS NOT NULL OR s.answer='' OR s.limited->>'choice'='close')))
                  AND (c.role<>'ADM' OR EXISTS(SELECT FROM members m WHERE m.project_id=c.project_id AND m.login=c.owner_login
                    AND (s.setup_grant=m.grant_id OR split_part(s.session_scope,'/',2)=md5(m.grant_id::text))))
                ORDER BY s.created_at,s.id) AS stopped,
            ARRAY(SELECT 'REV''s '||s.prompt||' in this chat since then (reference only): '||left(s.answer,8000) FROM runs s
                WHERE s.conversation_id=c.id AND s.live_drive IS NOT NULL AND s.status='complete'
                  AND (s.created_at,s.id)>(r.created_at,r.id) ORDER BY s.created_at,s.id) AS drives
         FROM conversations c JOIN runs me ON me.id=$2 AND me.conversation_id=c.id {} WHERE c.id=$1",latest()))
        .bind(conversation).bind(run).fetch_one(&app.db).await?;
    let reason = if gone {
        Reason::SessionGone
    } else {
        previous.reason(&now, run)
    };
    let switched = matches!(
        reason,
        Reason::ModelSwitch | Reason::LimitContinue | Reason::LimitFallback | Reason::Unavailable
    );
    let session = previous
        .session_id
        .filter(|_| matches!(reason, Reason::Continued | Reason::Compaction));
    // One fixed budget: a stored per-operator choice is no longer read.
    let budget = crate::compaction::HISTORY_BYTES;
    let (mut text, mut stats) = if session.is_some() {
        // The native session remembers its proposal. The host committed
        // the actual outcome after the provider finished.
        let mut receipt = previous
            .setup_receipt
            .as_deref()
            .filter(|_| previous.id != Some(run))
            // Answers saved before 0.4 began with this host stamp.
            .map(|s| {
                s.strip_prefix("Advice only · no operations ran\n\n")
                    .unwrap_or(s)
            })
            .map(|s| {
                format!(
                    "Previous setup result from the host\n{}\n",
                    excerpt(s, 4096)
                )
            })
            .unwrap_or_default();
        for note in previous.stopped.iter().chain(&previous.drives) {
            receipt += note;
            receipt.push('\n');
        }
        // Prior turns travel with the session, not as replay bytes. Carry
        // their count forward without reading the transcript on a resume.
        let turns = previous.turns.unwrap_or_default() + i64::from(previous.id != Some(run));
        let bytes = receipt.len();
        (
            receipt,
            json!({"turns":turns,"compacted":0,"omitted":0,"bytes":bytes,"budget":budget}),
        )
    } else {
        replay(app, run, conversation, budget).await?
    };
    let decisions = previous
        .session_decisions
        .filter(|_| session.is_some())
        .unwrap_or_default();
    let compacted = session.is_some() && previous.native_compacted == Some(true);
    if switched && let Some(provider) = previous.provider {
        text.push_str(&format!("Model switch from {} ({}) to {} ({}). Continue the same conversation. Only the person’s messages and final answers carry over from the chat.\n",
            provider,previous.model.as_deref().unwrap_or("default"),now.provider,now.model.unwrap_or("default")));
    }
    stats["resumed"] = json!(session.is_some());
    stats["switched"] = json!(switched);
    stats["native_compacted"] = json!(false);
    stats["regrounded"] = json!(compacted);
    // Older threads registered just their selected workloads. Compaction
    // clears the marks for notes but cannot change a Codex thread's tools.
    if session.is_some() && now.provider == "codex" {
        stats["codex_presets"] = json!(previous.codex_presets);
    }
    Ok(Handoff {
        stats,
        budget,
        compacted,
        parts: previous.session_parts.filter(|_| session.is_some()),
        reason,
        compaction: previous.compaction.filter(|_| compacted),
        session,
        text,
        decisions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_native_identity_matters_not_the_opening() {
        let run = Uuid::new_v4();
        let mut last = Prior {
            id: Some(Uuid::new_v4()),
            provider: Some("codex".into()),
            kind: Some("ask".into()),
            resumable: Some(true),
            session_id: Some(Uuid::new_v4()),
            session_parts: Some(json!({"opening":"old text","folder":"project"})),
            ..Default::default()
        };
        let mut now = Identity {
            provider: "codex",
            model: None,
            kind: "build",
            folder: "tree",
        };
        assert_eq!(last.reason(&now, run), Reason::Continued);
        last.session_parts.as_mut().unwrap()["opening"] = json!("new text");
        assert_eq!(last.reason(&now, run), Reason::Continued);
        last.provider = Some("opencode".into());
        now.provider = "opencode";
        assert_eq!(last.reason(&now, run), Reason::OpencodeScope);
        now.kind = "ask";
        assert_eq!(last.reason(&now, run), Reason::OpencodeScope);
        now.folder = "project";
        assert_eq!(last.reason(&now, run), Reason::Continued);
        last.resumable = Some(false);
        assert_eq!(last.reason(&now, run), Reason::Membership);
    }

    #[test]
    fn reasons_are_exactly_the_checked_list() {
        use Reason::*;
        let migration = include_str!("../migrations/0171_chat_continuity.sql");
        let list = migration
            .split_once("session_reason IN (")
            .unwrap()
            .1
            .split_once("))")
            .unwrap()
            .0;
        let reasons = [
            New,
            Continued,
            Membership,
            ModelSwitch,
            LimitContinue,
            LimitFallback,
            Unavailable,
            IndependentSteps,
            Compaction,
            SessionGone,
            OpencodeScope,
        ];
        assert_eq!(list.split(',').count(), reasons.len());
        for reason in reasons {
            let mut encoded = sqlx::postgres::PgArgumentBuffer::default();
            let _ = sqlx::Encode::<sqlx::Postgres>::encode_by_ref(&reason, &mut encoded).unwrap();
            let name = std::str::from_utf8(&encoded).unwrap();
            assert!(list.contains(&format!("'{name}'")), "{name}");
        }
    }

    fn exchange(question: &str, answer: &str, total: i64) -> Exchange {
        Exchange {
            prompt: question.into(),
            answer: answer.into(),
            total,
            full_size: (question.len() + answer.len() + 24) as i64,
        }
    }
    #[test]
    fn history_preserves_a_long_chat_in_order() {
        let turns: Vec<_> = (0..300)
            .rev()
            .map(|n| exchange(&format!("question {n}"), "answer", 300))
            .collect();
        let (s, m) = projection(&turns, 65536);
        assert!(
            s.contains("Operator: question 0\nAgent: answer\nOperator: question 1\nAgent: answer")
        );
        assert!(s.ends_with("Operator: question 299\nAgent: answer\n"));
        assert_eq!(m["compacted"], 0);
    }
    #[test]
    fn compact_long_unicode_and_preserve_both_ends() {
        let mut turns = vec![exchange("latest", "all done", 132)];
        turns.extend((0..94).map(|_| exchange("prior", &"✨".repeat(1500), 132)));
        turns.push(exchange("original objective", "first answer", 132));
        let (text, stats) = projection(&turns, 65536);
        assert!(text.contains("original objective") && text.ends_with("Agent: all done\n"));
        assert!(text.len() <= 65536);
        assert_eq!(stats["omitted"], 36);
        assert!(stats["compacted"].as_u64().unwrap() > 36);
        let (s, _) = projection(
            &[exchange(&"é".repeat(50000), &"🎯".repeat(50000), 1)],
            65536,
        );
        assert!(s.len() <= 65536 && s.contains("🎯"));
    }
}
