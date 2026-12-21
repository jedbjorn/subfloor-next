//! Interactive, per-Build confirmation. A changed preset is rejected at POST.
use super::{Client, Kind, Result, Uuid, Value, json, request};
use anyhow::{Context, ensure};
use std::io::{IsTerminal, Write};

fn label(value: &Value) -> String {
    let provider = if value["provider"] == "codex" {
        "Codex"
    } else {
        "Claude Code"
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
    selection: &mut Value,
    workloads: &[String],
) -> Result<Value> {
    if workloads.is_empty() {
        return Ok(Value::Null);
    }
    ensure!(
        matches!(kind, Kind::Build) && selection["provider"] == "codex",
        "Use --consult on a Build with --provider codex, --model and --effort."
    );
    ensure!(
        workloads.len() <= 3
            && workloads
                .iter()
                .enumerate()
                .all(|(i, w)| !workloads[..i].contains(w)),
        "Select each helper workload once."
    );
    ensure!(
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
        "Mixed helpers need interactive confirmation in a terminal."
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
    selection["expected"] = resolve(selection);
    eprintln!(
        "Mixed helpers for this Build
  Lead  {}",
        label(&selection["expected"])
    );
    let mut choices = Vec::new();
    for workload in workloads {
        let saved = presets
            .iter()
            .find(|p| p["role"] == "DEV" && p["workload"] == *workload)
            .with_context(|| format!("Save a DEV {workload} preset first."))?;
        ensure!(
            matches!(saved["provider"].as_str(), Some("codex" | "claude")),
            "Choose Codex or Claude Code helper presets."
        );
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
            eprintln!("    90% fallback  {} · {policy}", label(&fallback));
        }
        choices.push(json!({"workload":workload,"expected":primary,"expected_fallback":fallback}));
    }
    eprintln!(
        "A fresh Codex session replaces native delegation. DEV sends each helper a brief and snippet. Helpers have no tools."
    );
    eprintln!(
        "Up to five consultations across this Build and repairs, one at a time, including holds and failures. Each can run for 45 seconds."
    );
    eprintln!(
        "Further calls stop at 64,000 reported helper tokens. In-flight usage may exceed that limit."
    );
    eprintln!("At 90% usage a helper needs an eligible fallback. Unknown primary usage proceeds.");
    eprint!("Type yes to authorize these choices for this Build only > ");
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    ensure!(answer.trim() == "yes", "Build cancelled.");
    Ok(Value::Array(choices))
}
