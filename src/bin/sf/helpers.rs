//! Interactive confirmation of the models one turn may ask for advice. A
//! changed preset is rejected at POST.
use super::{Client, Kind, Result, Uuid, Value, json, request};
use anyhow::{Context, bail, ensure};
use std::io::{IsTerminal, Write};

fn label(value: &Value) -> String {
    let provider = match value["provider"].as_str() {
        Some("codex") => "Codex",
        Some("opencode") => "OpenCode",
        _ => "Claude Code",
    };
    let model = value["model"].as_str().unwrap_or("CLI default");
    let effort = value["effort"].as_str().unwrap_or("default");
    format!("{provider} · {model} · {effort} effort").replace(char::is_control, "")
}

pub(super) async fn confirm(
    client: &Client,
    base: &str,
    project: Uuid,
    kind: Kind,
    workloads: &[String],
) -> Result<Value> {
    if workloads.is_empty() {
        return Ok(Value::Null);
    }
    let turn = match kind {
        Kind::Ask => "Ask",
        Kind::Build => "Build",
        Kind::Sprint => bail!("Use --consult on an Ask or a Build."),
    };
    ensure!(
        workloads.len() <= 3
            && workloads
                .iter()
                .enumerate()
                .all(|(i, w)| !workloads[..i].contains(w)),
        "Select each subagent preset once."
    );
    ensure!(
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
        "Subagent presets need interactive confirmation in a terminal."
    );
    let state = request(client.get(format!("{base}/state?project={project}")))
        .await?
        .json::<Value>()
        .await?;
    ensure!(
        state["project_id"] == project.to_string(),
        "Project unavailable."
    );
    let presets = state["presets"].as_array().context("Missing DEV presets")?;
    let resolve = |item: &Value| {
        let mut lead =
            json!({"provider":item["provider"],"model":item["model"],"effort":item["effort"]});
        if lead["provider"] == "codex" {
            if lead["model"].is_null() && state["model"] != "Codex default" {
                lead["model"] = state["model"].clone();
            }
            if lead["effort"].is_null() && state["effort"] != "default" {
                lead["effort"] = state["effort"].clone();
            }
        }
        lead
    };
    eprintln!("Subagent presets for this {turn}");
    let mut choices = Vec::new();
    for workload in workloads {
        let saved = presets
            .iter()
            .find(|p| p["role"] == "DEV" && p["workload"] == *workload)
            .with_context(|| format!("Save a DEV {workload} preset first."))?;
        let primary = resolve(saved);
        let mut fallback = Value::Null;
        eprintln!("  {workload}  {}", label(&primary));
        if !saved["fallback"].is_null() {
            fallback = resolve(&saved["fallback"]);
            fallback["allow_unknown"] = json!(saved["fallback"]["allow_unknown"] == true);
            let policy = if fallback["allow_unknown"] == true {
                "allow unknown usage"
            } else {
                "require known capacity"
            };
            eprintln!("    Reserve fallback  {} · {policy}", label(&fallback));
        }
        choices.push(json!({"workload":workload,"expected":primary,"expected_fallback":fallback}));
    }
    eprintln!("They read the project and change nothing. Calls may be charged.");
    eprint!("Type yes to allow them for this {turn} > ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    ensure!(answer.trim() == "yes", "Cancelled.");
    Ok(Value::Array(choices))
}
