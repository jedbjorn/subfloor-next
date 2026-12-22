//! Receipts for server and CLI updates. The update logic and its limits stay
//! in `server_update` and `harness_updates`; DevOps only starts what the
//! owner could start there.
use super::reply::{CliVerb, UpdateVerb};
use serde_json::Value;

/// CLI updates, like the Settings screen that runs them, only follow a
/// request made on the server itself.
pub(super) const LOOPBACK: &str = "CLI updates can only be seen and started from Subfloor opened on the server itself. Ask DevOps from there, or use Settings → Connections → CLI updates there.";

pub(super) fn server_receipt(verb: UpdateVerb, state: &Value) -> String {
    let running = state["running"]["label"].as_str().unwrap_or("unknown");
    let available = state["available"]["version"]
        .as_str()
        .or_else(|| state["available"]["revision"].as_str());
    let problem = state["problem"].as_str();
    match verb {
        UpdateVerb::Check => match (problem, available) {
            (Some(problem), _) => format!("Checked for a server update. {problem}"),
            (None, Some(v)) => {
                format!(
                    "Checked for a server update: {v} is available. This server runs {running}."
                )
            }
            (None, None) => {
                format!("Checked for a server update: none. This server runs {running}.")
            }
        },
        UpdateVerb::Schedule => format!(
            "Scheduled the server update{}. It starts once no work runs, including this request, then restarts the server.",
            available.map(|v| format!(" to {v}")).unwrap_or_default()
        ),
        UpdateVerb::Cancel => "Cancelled the waiting server update. Nothing changed.".into(),
    }
}

pub(super) fn cli_receipt(cli: &str, verb: CliVerb) -> String {
    match verb {
        CliVerb::Check => format!(
            "Asked the host to check the {cli} CLI. It runs when no work is running, so after this request; the result shows in Settings and the next DevOps picture."
        ),
        CliVerb::Update => format!(
            "Asked the host to update the {cli} CLI with its own updater. It runs when no work is running, so after this request; the result shows in Settings and the next DevOps picture."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn update_receipts_say_what_the_host_found() {
        let state =
            json!({"running":{"label":"0.4.0"},"available":{"version":"0.4.1"},"problem":null});
        assert_eq!(
            server_receipt(UpdateVerb::Check, &state),
            "Checked for a server update: 0.4.1 is available. This server runs 0.4.0."
        );
        assert!(server_receipt(UpdateVerb::Schedule, &state).contains(" to 0.4.1."));
        let unsupported = json!({"running":{"label":"0.4.0"},"available":null,
            "problem":"This server was not started from an install that can update itself."});
        assert!(server_receipt(UpdateVerb::Check, &unsupported).ends_with("update itself."));
        assert!(cli_receipt("codex", CliVerb::Update).contains("codex CLI"));
    }
}
