//! Context readings from each harness's stream, the auto-compact limit a
//! launch passes, and the host-issued compaction of a saved session.
use super::{Job, Progress};
use crate::compaction::{Compacted, Reading};
use anyhow::{Result, bail};
use serde_json::Value;
use std::path::PathBuf;
use uuid::Uuid;

fn count(value: &Value) -> Option<i64> {
    value.as_i64().filter(|n| *n >= 0)
}

/// One Claude Code stream-json event of the turn's own top-level message.
/// An assistant message carries its request's usage; a compact boundary its
/// sizes; the result the model's window.
pub(super) fn claude(reading: &mut Reading, event: &Value) {
    match event["type"].as_str() {
        Some("assistant") if event["message"]["model"] != "<synthetic>" => {
            let usage = &event["message"]["usage"];
            let parts = [
                count(&usage["input_tokens"]),
                count(&usage["cache_read_input_tokens"]),
                count(&usage["cache_creation_input_tokens"]),
            ];
            if parts.iter().any(Option::is_some) {
                reading.context = Some(parts.iter().flatten().sum());
                reading.cached = parts[1];
                reading.cache_write = parts[2];
            }
        }
        Some("system") if event["subtype"] == "compact_boundary" => {
            let meta = &event["compact_metadata"];
            let done = Compacted {
                before: count(&meta["pre_tokens"]).or(reading.context),
                after: count(&meta["post_tokens"]),
            };
            // The larger size before is no longer true.
            reading.context = done.after;
            reading.compactions.push(done);
        }
        Some("result") => {
            if let Some(models) = event["modelUsage"].as_object() {
                // One model per turn here: no delegation tools are offered.
                reading.window = models
                    .values()
                    .filter_map(|m| count(&m["contextWindow"]))
                    .max()
                    .or(reading.window);
            }
        }
        _ => {}
    }
}

/// One Codex app-server notification of the turn's own thread.
/// `inputTokens` already counts the cached part. A compaction item carries
/// no sizes: the size before is the last reading, the size after is the
/// usage update with no input side that follows it.
pub(super) fn codex(reading: &mut Reading, frame: &Value) {
    let params = &frame["params"];
    match frame["method"].as_str() {
        Some("thread/tokenUsage/updated") => {
            let usage = &params["tokenUsage"];
            let last = &usage["last"];
            reading.window = count(&usage["modelContextWindow"]).or(reading.window);
            let input = count(&last["inputTokens"]).filter(|n| *n > 0);
            if let Some(input) = input {
                reading.context = Some(input);
                reading.cached = count(&last["cachedInputTokens"]);
                reading.cache_write = count(&last["cacheWriteInputTokens"]);
            } else if let Some(open) = reading.open.as_mut() {
                open.after = count(&last["totalTokens"]).or(open.after);
                if reading.open_done {
                    finish_codex(reading);
                }
            }
        }
        Some("item/started") if params["item"]["type"] == "contextCompaction" => {
            reading.open = Some(Compacted {
                before: reading.context,
                after: None,
            });
            reading.open_done = false;
        }
        Some("item/completed") if params["item"]["type"] == "contextCompaction" => {
            if reading.open.is_none() {
                reading.open = Some(Compacted {
                    before: reading.context,
                    after: None,
                });
            }
            reading.open_done = true;
            if reading.open.as_ref().is_some_and(|o| o.after.is_some()) {
                finish_codex(reading);
            }
        }
        Some("turn/completed") if reading.open_done => finish_codex(reading),
        _ => {}
    }
}

fn finish_codex(reading: &mut Reading) {
    if let Some(done) = reading.open.take() {
        reading.context = done.after;
        reading.compactions.push(done);
    }
    reading.open_done = false;
}

/// One OpenCode update of the turn's own session. `used` is the whole last
/// request, its answer included. A compaction carries no sizes.
pub(super) fn opencode(reading: &mut Reading, frame: &Value) {
    let update = &frame["params"]["update"];
    if update["sessionUpdate"] == "usage_update" {
        reading.context = count(&update["used"]).or(reading.context);
        reading.window = count(&update["size"]).or(reading.window);
    } else if super::opencode::acp::compaction(frame) == Some("completed") {
        let before = reading.context.take();
        reading.compactions.push(Compacted {
            before,
            after: None,
        });
    }
}

impl Progress {
    pub(super) fn opencode_context(&self, frame: &Value) {
        opencode(&mut self.context.lock().expect("context reading"), frame);
    }
    pub(super) fn claude_context(&self, event: &Value) {
        claude(&mut self.context.lock().expect("context reading"), event);
    }
    pub(super) fn codex_context(&self, frame: &Value) {
        codex(&mut self.context.lock().expect("context reading"), frame);
    }
    pub(super) fn take_context(&self) -> Reading {
        let mut reading = std::mem::take(&mut *self.context.lock().expect("context reading"));
        finish_codex(&mut reading);
        reading
    }
}

/// Claude Code's `--autocompact` for this launch: the fixed limit on a model
/// whose 1M window this server has seen; otherwise Claude Code keeps its own
/// automatic compaction near the model's window.
pub(super) fn claude_args(job: &Job, help: &str) -> Vec<String> {
    let window = crate::compaction::window("claude", job.model.as_deref());
    match crate::compaction::limit("claude", window) {
        Some(limit) if help.contains("--autocompact") => {
            vec!["--autocompact".into(), limit.to_string()]
        }
        _ => Vec::new(),
    }
}

/// Codex's auto-compact limit, set in the thread configuration of
/// `thread/start` and `thread/resume`.
pub(super) fn codex_config(params: &mut Value) {
    if let Some(limit) = crate::compaction::limit("codex", None) {
        params["config"]["model_auto_compact_token_limit"] = limit.into();
    }
}

/// A host-issued compaction of one saved session.
pub(crate) struct Compaction {
    pub provider: String,
    pub executable: PathBuf,
    pub cwd: PathBuf,
    pub profile: Option<PathBuf>,
    pub session: Uuid,
    pub model: Option<String>,
    pub opencode: Option<super::opencode::Launch>,
    /// The chat's size before, when the harness does not report it.
    pub before: Option<i64>,
}

/// What a compaction reported.
#[derive(Debug, Default)]
pub(crate) struct Compact {
    pub before: Option<i64>,
    pub after: Option<i64>,
    pub window: Option<i64>,
    /// The harness's own reason it did not compact.
    pub refused: Option<String>,
    pub usage: crate::models::Telemetry,
}

/// Ask the harness to compact the session. The time limit is the caller's.
pub(crate) async fn compact(spec: &Compaction) -> Result<Compact> {
    super::confine::check().await?;
    match spec.provider.as_str() {
        "claude" => super::claude::compact(spec).await,
        "codex" => super::codex::compact(spec).await,
        "opencode" => super::opencode::compact(spec).await,
        _ => bail!("This harness has no compaction the host can start."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_reads_the_last_request_and_the_window() {
        let mut r = Reading::default();
        claude(
            &mut r,
            &json!({"type":"assistant","message":{"model":"m","usage":{
                "input_tokens":2,"cache_read_input_tokens":649,"cache_creation_input_tokens":3391,"output_tokens":4}}}),
        );
        assert_eq!(
            (r.context, r.cached, r.cache_write),
            (Some(4042), Some(649), Some(3391))
        );
        claude(
            &mut r,
            &json!({"type":"assistant","message":{"model":"<synthetic>","usage":{"input_tokens":0}}}),
        );
        assert_eq!(r.context, Some(4042));
        claude(
            &mut r,
            &json!({"type":"system","subtype":"compact_boundary","compact_metadata":{
                "trigger":"auto","pre_tokens":4046,"post_tokens":1008}}),
        );
        assert_eq!(r.context, Some(1008));
        assert_eq!(
            r.compactions,
            vec![Compacted {
                before: Some(4046),
                after: Some(1008)
            }]
        );
        claude(
            &mut r,
            &json!({"type":"result","modelUsage":{"claude-haiku-5-5":{"contextWindow":1000000}}}),
        );
        assert_eq!(r.window, Some(1_000_000));
    }

    #[test]
    fn opencode_reads_its_size_and_a_compaction() {
        let mut r = Reading::default();
        let frame = |update: Value| json!({"method":"session/update","params":{"update":update}});
        opencode(
            &mut r,
            &frame(json!({"sessionUpdate":"usage_update","used":120_000,"size":200_000})),
        );
        assert_eq!((r.context, r.window), (Some(120_000), Some(200_000)));
        for status in ["started", "completed"] {
            opencode(
                &mut r,
                &frame(json!({"sessionUpdate":"session_info_update",
                    "_meta":{"opencode/compaction":{"status":status,"reason":"auto"}}})),
            );
        }
        assert_eq!((r.context, r.compactions.len()), (None, 1));
        assert_eq!(r.compactions[0].before, Some(120_000));
    }

    #[test]
    fn codex_reads_input_and_the_size_after_a_compaction() {
        let mut r = Reading::default();
        let usage = |input: i64, total: i64| {
            json!({"method":"thread/tokenUsage/updated","params":{"tokenUsage":{
                "last":{"inputTokens":input,"cachedInputTokens":input/2,"cacheWriteInputTokens":0,
                    "outputTokens":1,"reasoningOutputTokens":0,"totalTokens":total},
                "total":{"totalTokens":total},"modelContextWindow":272000}}})
        };
        codex(&mut r, &usage(260_000, 260_001));
        assert_eq!(
            (r.context, r.cached, r.window),
            (Some(260_000), Some(130_000), Some(272_000))
        );
        codex(
            &mut r,
            &json!({"method":"item/started","params":{"item":{"type":"contextCompaction","id":"c"}}}),
        );
        codex(&mut r, &usage(0, 31_000));
        codex(
            &mut r,
            &json!({"method":"item/completed","params":{"item":{"type":"contextCompaction","id":"c"}}}),
        );
        assert_eq!(
            r.compactions,
            vec![Compacted {
                before: Some(260_000),
                after: Some(31_000)
            }]
        );
        assert_eq!(r.context, Some(31_000));
        // An item with no size after is still recorded once the turn ends.
        codex(
            &mut r,
            &json!({"method":"item/completed","params":{"item":{"type":"contextCompaction","id":"d"}}}),
        );
        codex(&mut r, &json!({"method":"turn/completed","params":{}}));
        assert_eq!(r.compactions.len(), 2);
    }
}
