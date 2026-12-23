//! Only Codex's built-in request_user_input questions. Never infer questions
//! from agent messages, MCP elicitation or permission requests.
use super::{Interactive, Job};
use crate::questions::{self, Choice, Field};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

pub(super) const METHOD: &str = "item/tool/requestUserInput";

pub(super) struct Waiting<'a> {
    pub id: Value,
    pub reply: questions::Pending<'a>,
    fields: Vec<(String, Field)>,
}

// The CLI supplies the free-form Other choice for ordinary model questions.
// Require that exact form. Decline secret, approval and unfamiliar shapes,
// including extra fields on questions or options.
fn fields(params: &Value) -> Option<Vec<(String, Field)>> {
    let source = params["questions"].as_array()?;
    if !(1..=8).contains(&source.len()) {
        return None;
    }
    let mut keys = HashSet::new();
    let mut fields = Vec::new();
    for q in source {
        let id = q["id"].as_str()?;
        let options = q["options"].as_array()?;
        if q.as_object()?.len() != 6
            || q["isSecret"] != false
            || q["isOther"] != true
            || id.is_empty()
            || !questions::safe(id, 128)
            || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || !keys.insert(id)
            || !(2..=20).contains(&options.len())
        {
            return None;
        }
        let mut choices = Vec::new();
        for option in options {
            if option.as_object()?.len() != 2 {
                return None;
            }
            choices.push(Choice {
                label: option["label"].as_str()?.to_owned(),
                description: option["description"].as_str()?.to_owned(),
            });
        }
        fields.push((
            id.to_owned(),
            Field {
                header: q["header"].as_str()?.to_owned(),
                question: q["question"].as_str()?.to_owned(),
                options: choices,
                multiple: false,
                custom: true,
                min: 1,
                max: 1,
                command: None,
            },
        ));
    }
    Some(fields)
}

pub(super) async fn open<'a>(
    job: &'a Job,
    thread: &str,
    id: &Value,
    params: &Value,
    received: Instant,
) -> Result<Option<Waiting<'a>>> {
    // Codex 0.178.0 sets isBlocking=false even when it waits for the
    // operator. Respect the optional provider deadline and any withdrawal.
    if params.as_object().is_none_or(|p| p.len() != 6) || !params["isBlocking"].is_boolean() {
        return Ok(None);
    }
    let ttl = match params.get("autoResolutionMs") {
        Some(Value::Null) => None,
        Some(ms) if ms.is_u64() => ms
            .as_u64()
            .map(|n| Duration::from_millis(n).saturating_sub(received.elapsed())),
        _ => return Ok(None),
    };
    let Some(fields) = fields(params) else {
        return Ok(None);
    };
    let form = fields.iter().map(|(_, f)| f.clone()).collect();
    let reply = questions::open(job, thread, &id.to_string(), form, ttl).await?;
    Ok(reply.map(|reply| Waiting {
        id: id.clone(),
        reply,
        fields,
    }))
}

/// Names no question: what the host says, never the operator.
const RECEIPT: &str = "host_receipt";

impl Waiting<'_> {
    pub async fn send(
        self,
        job: &Job,
        server: &mut Interactive,
        reply: questions::Reply,
    ) -> Result<()> {
        // An empty map means no answer. Never manufacture a default choice
        // or put a skip or timeout message in the operator's words. A missed
        // question carries the host's receipt under a key of its own, which
        // names no question.
        let mut answers = serde_json::Map::new();
        if let Some(values) = &reply.answers {
            ensure!(
                values.len() == self.fields.len(),
                "Unexpected Codex answer count"
            );
            for ((key, field), value) in self.fields.into_iter().zip(values) {
                let text = match value.choices.as_slice() {
                    [i] if value.text.is_empty() => {
                        &field.options.get(*i).context("Unknown Codex option")?.label
                    }
                    [] if !value.text.trim().is_empty() => &value.text,
                    _ => anyhow::bail!("Expected one Codex choice or typed answer"),
                };
                answers.insert(key, json!({"answers":[text]}));
            }
        }
        if let Some(receipt) = reply.missed() {
            answers.insert(RECEIPT.into(), json!({"answers":[receipt]}));
        }
        server
            .send(&json!({"id":self.id,"result":{"answers":answers}}))
            .await?;
        reply.sent(job).await
    }
}
