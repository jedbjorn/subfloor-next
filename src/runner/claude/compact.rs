//! A host-issued compaction of a saved Claude Code session: a resumed
//! headless run whose whole prompt is `/compact`.
//!
//! Turns launch with `--disable-slash-commands`, which also turns `/compact`
//! away ("isn't available in this environment"). This one launch leaves it
//! out and is otherwise the narrowest there is: no tools at all, safe mode
//! (no CLAUDE.md, skills, plugins, hooks, MCP servers or custom commands),
//! restricted mode, at most one turn, and a prompt the host wrote. No text
//! from the operator or a model reaches it, so slash commands stay closed to
//! both everywhere else.
use super::super::{
    context::{self, Compact, Compaction},
    process,
};
use crate::models::Telemetry;
use crate::vault::detect::{self, At, Direction};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

/// The whole prompt of the run.
pub(crate) const PROMPT: &str = "/compact";

pub(in crate::runner) async fn compact(spec: &Compaction) -> Result<Compact> {
    let runtime = process::scratch()?;
    let scratch = process::scratch()?;
    let mut cmd = process::harness(
        &spec.executable,
        &spec.cwd,
        "CLAUDE_CONFIG_DIR",
        spec.profile.as_deref(),
        // A compaction runs no commands: no shell, so no SSH agent.
        false,
        None,
    )?;
    cmd.env("XDG_RUNTIME_DIR", runtime.path())
        .env("TMPDIR", scratch.path())
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .args([
            "--print",
            PROMPT,
            "--verbose",
            "--output-format",
            "stream-json",
        ])
        .args([
            "--restricted",
            "--safe-mode",
            "--strict-mcp-config",
            "--no-chrome",
        ])
        .args([
            "--settings",
            r#"{"disableAllHooks":true,"autoMemoryEnabled":false}"#,
        ])
        .args(["--tools", "", "--permission-mode", "dontAsk"])
        .args(["--permission-prompts", "none", "--max-turns", "1"]);
    if let Some(model) = &spec.model {
        cmd.arg(format!("--model={model}"));
    }
    // The session keeps its limit after the compaction.
    let window = crate::compaction::window("claude", spec.model.as_deref());
    if let Some(limit) = crate::compaction::limit("claude", window) {
        cmd.args(["--autocompact", &limit.to_string()]);
    }
    cmd.arg("--resume").arg(spec.session.to_string());
    // The summary streams back too; the host reads only the fields below.
    let output = process::output(&mut cmd, 16 << 20)
        .await
        .context("Claude Code did not finish the compaction")?;
    read(&output, spec)
}

fn read(output: &str, spec: &Compaction) -> Result<Compact> {
    // The summary becomes the session's context: scan it as a turn's answer.
    detect::seen(At::new("compaction", Direction::Model), output);
    let mut out = Compact::default();
    let mut reading = crate::compaction::Reading {
        context: spec.before,
        ..Default::default()
    };
    let mut result = None;
    for line in output.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if !event["session_id"]
            .as_str()
            .is_none_or(|id| id == spec.session.to_string())
        {
            bail!("Claude Code compacted a different session");
        }
        match (event["type"].as_str(), event["subtype"].as_str()) {
            (Some("system"), Some("status")) if event["compact_result"] == "failed" => {
                out.refused = Some(reason(&event["compact_error"]));
            }
            (Some("assistant"), _) if event["message"]["model"] == "<synthetic>" => {
                // "Not enough messages to compact." and the like.
                if out.refused.is_none() {
                    out.refused = event["message"]["content"][0]["text"]
                        .as_str()
                        .map(|t| reason(&json!(t)));
                }
            }
            (Some("result"), _) => result = Some(event.clone()),
            _ => {}
        }
        context::claude(&mut reading, &event);
    }
    let result = result.context("Claude Code ended the compaction without a result")?;
    if result["is_error"] == true {
        bail!("Claude Code reported an error during the compaction");
    }
    if let Some(done) = reading.compactions.pop() {
        out.before = done.before;
        out.after = done.after;
        out.refused = None;
    } else if out.refused.is_none() {
        out.refused = Some("Claude Code did not report a compaction.".into());
    }
    out.window = reading.window;
    // The run's `usage` is all zeros: the summarising request is counted
    // only in `modelUsage`, which is this process's own total.
    let mut spent = json!({});
    if let Some(models) = result["modelUsage"].as_object() {
        for (key, field) in [
            ("input", "inputTokens"),
            ("cached", "cacheReadInputTokens"),
            ("cache_write", "cacheCreationInputTokens"),
            ("output", "outputTokens"),
        ] {
            let sum: i64 = models
                .values()
                .filter_map(|m| m[field].as_i64().filter(|n| *n >= 0))
                .sum();
            spent[key] = sum.into();
        }
    }
    out.usage = Telemetry::compaction(&spent);
    Ok(out)
}

/// Claude Code's own words, short and on one line.
fn reason(value: &Value) -> String {
    let text = value
        .as_str()
        .unwrap_or("Claude Code could not compact this chat.");
    let text = text.trim().trim_start_matches("Error:").trim();
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = line.chars().take(200).collect();
    detect::scrub_owned(At::new("compaction", Direction::Host), short)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn spec(session: Uuid) -> Compaction {
        Compaction {
            provider: "claude".into(),
            executable: "claude".into(),
            cwd: "/".into(),
            profile: None,
            session,
            model: None,
            before: Some(5000),
        }
    }

    #[test]
    fn reads_claude_code_2_1_354_compactions_and_refusals() {
        let s = Uuid::new_v4();
        let done = [
            json!({"type":"system","subtype":"status","status":"compacting","session_id":s}),
            json!({"type":"system","subtype":"status","status":null,"compact_result":"success","session_id":s}),
            json!({"type":"system","subtype":"compact_boundary","session_id":s,"compact_metadata":{
                "trigger":"manual","pre_tokens":4317,"post_tokens":1003}}),
            json!({"type":"result","subtype":"success","is_error":false,"num_turns":0,"local_command":"compact",
                "session_id":s,"usage":{"input_tokens":0},"modelUsage":{"claude-haiku-5-5":{
                "inputTokens":3751,"outputTokens":1743,"cacheReadInputTokens":9638,
                "cacheCreationInputTokens":7061,"contextWindow":1000000}}}),
        ]
        .map(|v| v.to_string())
        .join("\n");
        let out = read(&done, &spec(s)).unwrap();
        assert_eq!(
            (out.before, out.after, out.window),
            (Some(4317), Some(1003), Some(1_000_000))
        );
        assert!(out.refused.is_none());
        assert_eq!(
            out.usage.spent(),
            [Some(3751), Some(9638), Some(7061), Some(1743)]
        );
        let refused = [
            json!({"type":"system","subtype":"status","status":null,"compact_result":"failed",
                "compact_error":"Not enough messages to compact.","session_id":s}),
            json!({"type":"assistant","session_id":s,"message":{"model":"<synthetic>","content":[
                {"type":"text","text":"Not enough messages to compact."}]}}),
            json!({"type":"result","subtype":"success","is_error":false,"num_turns":0,"session_id":s,
                "local_command":"compact","result":"Not enough messages to compact."}),
        ]
        .map(|v| v.to_string())
        .join("\n");
        let out = read(&refused, &spec(s)).unwrap();
        assert_eq!(
            out.refused.as_deref(),
            Some("Not enough messages to compact.")
        );
        let other = json!({"type":"result","session_id":Uuid::new_v4()}).to_string();
        assert!(read(&other, &spec(s)).is_err());
    }
}
