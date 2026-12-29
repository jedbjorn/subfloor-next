//! An operator-triggered, read-only exchange with the local Codex app-server.
//! Don't open a thread, inspect its history, or request account credentials.
//! Keep only sign-in status and whether a quota error applies to this account.
use super::{catalog::text, effort_level, model_id};
use crate::runner::process;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

pub(super) async fn inspect(cli: &Path, home: Option<&Path>) -> Result<Value> {
    timeout(Duration::from_secs(10), read(cli, home)).await?
}

async fn read(cli: &Path, home: Option<&Path>) -> Result<Value> {
    let dir = process::scratch()?;
    let mut cmd = process::provider(cli, dir.path(), "CODEX_HOME", home)?;
    cmd.env("XDG_RUNTIME_DIR", dir.path())
        .env("TMPDIR", dir.path());
    let mut child = cmd
        .args(["app-server", "--listen", "stdio://"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let group = process::ProcessGroup(child.id().context("missing probe PID")? as i32);
    let mut input = child.stdin.take().context("no probe input")?;
    let stdout = child.stdout.take().context("no probe output")?;
    let mut lines = BufReader::new(stdout.take(1024 * 1024)).lines();
    input.write_all(concat!(
        r#"{"id":1,"method":"initialize","params":{"clientInfo":{"name":"subfloor","title":"Subfloor","version":"0.1.0"}}}"#, "\n"
    ).as_bytes()).await?;
    let mut initialized = false;
    let (mut models, mut limits, mut account) = (None, None, None);
    while let Some(line) = lines.next_line().await? {
        let reply: Value = serde_json::from_str(&line)?;
        match reply["id"].as_u64() {
            Some(1) if !initialized => {
                ensure!(reply["result"].is_object(), "Codex initialization failed");
                initialized = true;
                input.write_all(concat!(
                    r#"{"method":"initialized"}"#,"\n",
                    r#"{"id":2,"method":"model/list","params":{"limit":100,"includeHidden":false}}"#,"\n",
                    r#"{"id":3,"method":"account/rateLimits/read"}"#,"\n",
                    r#"{"id":4,"method":"account/read","params":{}}"#,"\n"
                ).as_bytes()).await?;
            }
            Some(2) if initialized => models = Some(model_list(&reply["result"])),
            Some(3) if initialized => {
                limits = Some((windows(&reply["result"]), reply["error"].is_object()));
            }
            // An older CLI answers with an error. Then sign-in stays unknown.
            Some(4) if initialized => {
                let result = &reply["result"];
                account = Some((signed_in(result), result["account"]["type"] == "apiKey"));
            }
            _ => continue,
        }
        if models.is_some() && limits.is_some() && account.is_some() {
            break;
        }
    }
    drop(group);
    let _ = child.wait().await;
    let models = models.unwrap_or_default();
    let (limits, limits_failed) = limits.unwrap_or_default();
    let (signed_in, api_key) = account.unwrap_or_default();
    ensure!(
        signed_in == Some(false) || !models.is_empty() || !limits.is_empty(),
        "No readings"
    );
    Ok(
        json!({"models":models,"windows":limits,"signed_in":signed_in,
        "limits_failed":limits_failed && signed_in != Some(false) && !api_key}),
    )
}

// Never keep the account object, with its email, plan or workspace.
fn signed_in(result: &Value) -> Option<bool> {
    if result["account"].is_object() {
        Some(true)
    } else if result["account"].is_null() && result["requiresOpenaiAuth"] == true {
        Some(false)
    } else {
        None
    }
}

fn model_list(result: &Value) -> Vec<Value> {
    result["data"]
        .as_array()
        .into_iter()
        .flatten()
        .take(100)
        .filter_map(|m| {
            if m["hidden"] == true {
                return None;
            }
            let id = m["model"].as_str().filter(|s| model_id(s))?;
            let efforts: Vec<_> = m["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| e["reasoningEffort"].as_str().filter(|s| effort_level(s)))
                .take(10)
                .collect();
            // Labels and descriptions are display text from the CLI. Keep
            // them only when short and plain. The ID stays the stored value.
            let mut row = json!({"id":id,"efforts":efforts});
            if let Some(label) = text(&m["displayName"], 64) {
                row["label"] = label.into();
            }
            if let Some(description) = text(&m["description"], 160) {
                row["description"] = description.into();
            }
            if m["isDefault"] == true {
                row["default"] = true.into();
            }
            // Codex takes a model without this field for one that sees.
            if let Some(takes) = m["inputModalities"].as_array()
                && !takes.iter().any(|kind| kind == "image")
            {
                row["text_only"] = true.into();
            }
            Some(row)
        })
        .collect()
}

pub(crate) fn windows(result: &Value) -> Vec<Value> {
    let mut readings = Vec::new();
    let mut add = |id: &str, bucket: &Value| {
        let name = if model_id(id) { id } else { "other" };
        for field in ["primary", "secondary"] {
            let window = &bucket[field];
            if !window.is_object() {
                continue;
            }
            let used = window["usedPercent"]
                .as_f64()
                .filter(|v| (0.0..=100.0).contains(v));
            let minutes = window["windowDurationMins"]
                .as_u64()
                .filter(|v| *v > 0 && *v <= i32::MAX as u64);
            let reset = window["resetsAt"]
                .as_u64()
                .filter(|s| *s > 0 && *s < 253402300800);
            readings.push(json!({"bucket":name,"minutes":minutes,"used":used,"reset":reset}));
        }
    };
    if let Some(all) = result["rateLimitsByLimitId"]
        .as_object()
        .filter(|m| !m.is_empty())
    {
        for (id, bucket) in all.iter().take(32) {
            add(id, bucket);
        }
    } else {
        let bucket = &result["rateLimits"];
        add(bucket["limitId"].as_str().unwrap_or("codex"), bucket);
    }
    readings
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[tokio::test]
    async fn probe_uses_only_read_methods_and_discards_extra_fields() {
        let dir = process::scratch().unwrap();
        let cli = dir.path().join("mock");
        fs::write(&cli,r#"#!/bin/sh
set -eu
[ "$*" = "app-server --listen stdio://" ]
read -r init
echo '{"id":1,"result":{}}'
read -r ready
read -r models
read -r limits
read -r account
case "$ready $models $limits $account" in
  *initialized*model/list*account/rateLimits/read*account/read*) ;;
  *) exit 1 ;;
esac
echo '{"id":3,"result":{"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":79,"windowDurationMins":300,"resetsAt":1900000000},"secondary":{"usedPercent":101}}},"extra":"discard"}}'
echo '{"id":2,"result":{"data":[{"model":"sample","displayName":"Sample 1","description":"Fast <b>","isDefault":true,"inputModalities":["text","image"],"supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"ultra"}]},{"model":"reader","inputModalities":["text"]},{"model":"discard","hidden":true}]}}'
echo '{"id":4,"result":{"account":null,"userId":"discard","requiresOpenaiAuth":true}}'
"#).unwrap();
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
        let cache = inspect(&cli, None).await.unwrap();
        assert_eq!(
            cache["models"],
            json!([
                {"id":"sample","label":"Sample 1","default":true,"efforts":["high"]},
                {"id":"reader","efforts":[],"text_only":true}
            ])
        );
        assert_eq!(cache["signed_in"], false);
        assert_eq!(cache["windows"][0]["used"], 79.0);
        assert!(cache["windows"][1]["used"].is_null());
        assert!(!cache.to_string().contains("discard"));
    }
}
