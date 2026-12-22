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
        out.push_str(&format!("Auto-compacted history. {} earlier exchanges are excerpted or omitted. Preserve the operator's latest direction.\n",total-full));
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

#[derive(FromRow)]
struct Prior {
    provider: String,
    model: Option<String>,
    session_id: Option<Uuid>,
    scope_matches: bool,
    answered: bool,
    session_decisions: Vec<Uuid>,
    skills: Vec<String>,
    native_compacted: bool,
    setup_receipt: Option<String>,
}

pub struct Handoff {
    pub session: Option<Uuid>,
    pub text: String,
    pub decisions: Vec<Uuid>,
    pub skills_loaded: bool,
    pub stats: Value,
    pub budget: i32,
    /// The resumed session was compacted since its last reply.
    pub compacted: bool,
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

pub async fn prepare(
    app: &App,
    run: Uuid,
    conversation: Uuid,
    provider: &str,
    model: Option<&str>,
    boot: &str,
    skills: &[String],
) -> sqlx::Result<Handoff> {
    // Compare the stable scope, including caller, selected skills, active
    // decisions, approved access mode and worktree. A failed/interrupted turn
    // never implicitly reuses a possibly partially executed native context.
    let previous = sqlx::query_as::<_, Prior>(
        "SELECT provider,model,session_id,session_decisions,
        array_remove(skills,'subfloor-docs') AS skills,native_compacted,
        CASE WHEN setup_grant IS NOT NULL AND (setup_taken OR status='blocked') THEN answer END AS setup_receipt,
        coalesce(split_part(session_scope,'/',1)=md5($3),false)
        AND setup_grant IS NOT DISTINCT FROM (SELECT setup_grant FROM runs WHERE id=$2)
        AND NOT EXISTS(
          SELECT FROM decisions d WHERE d.id=ANY(runs.session_decisions) AND d.status<>'active'
        ) scope_matches,
        (answer<>'' AND status IN ('complete','verified','blocked','failed')) answered
        FROM runs WHERE conversation_id=$1 AND id<>$2 ORDER BY created_at DESC,id DESC LIMIT 1",
    )
    .bind(conversation)
    .bind(run)
    .bind(boot)
    .fetch_optional(&app.db)
    .await?;
    let switched = previous
        .as_ref()
        .is_some_and(|p| p.provider != provider || p.model.as_deref() != model);
    let session = previous
        .as_ref()
        .filter(|p| !switched && p.scope_matches && p.answered)
        .and_then(|p| p.session_id);
    // One fixed budget: a stored per-operator choice is no longer read.
    let budget = crate::compaction::HISTORY_BYTES;
    let (mut text, mut stats) = if session.is_some() {
        // The native session remembers its proposal. The host committed
        // the actual outcome after the provider finished.
        let receipt = previous
            .as_ref()
            .and_then(|p| p.setup_receipt.as_deref())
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
        let bytes = receipt.len();
        (
            receipt,
            json!({"turns":0,"compacted":0,"omitted":0,"bytes":bytes,"budget":budget}),
        )
    } else {
        replay(app, run, conversation, budget).await?
    };
    let decisions = previous
        .as_ref()
        .filter(|_| session.is_some())
        .map(|p| p.session_decisions.clone())
        .unwrap_or_default();
    let skills_loaded = session.is_some()
        && previous
            .as_ref()
            .is_some_and(|p| p.skills == skills && !p.native_compacted);
    let compacted = session.is_some() && previous.as_ref().is_some_and(|p| p.native_compacted);
    if let Some(prior) = previous.filter(|_| switched) {
        text.push_str(&format!("Model switch from {} ({}) to {} ({}). Continue the same conversation. Only operator messages and final answers carry over from the chat.\n",
            prior.provider,prior.model.as_deref().unwrap_or("default"),provider,model.unwrap_or("default")));
    }
    stats["resumed"] = json!(session.is_some());
    stats["switched"] = json!(switched);
    stats["native_compacted"] = json!(false);
    stats["regrounded"] = json!(compacted);
    Ok(Handoff {
        stats,
        budget,
        compacted,
        skills_loaded,
        session,
        text,
        decisions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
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
