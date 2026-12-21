//! One read-only tool backed by the guides compiled into this host. Every
//! harness offers it the same way (`lead_tools`).
//! Keep its schema independent of the guide revision for native resume.
use super::Job;
use serde_json::{Value, json};

pub(crate) const NAME: &str = "subfloor_docs";
pub(crate) const LIMIT: usize = 6;
pub(crate) const ARGUMENTS: &str = "Pass only a short query string.";
pub(crate) const LIMITED: &str = "Guide lookup limit reached for this turn.";

pub(crate) fn enabled(job: &Job) -> bool {
    // Stream snapshots and text-only consultations never receive this tool.
    matches!(
        job.kind.as_str(),
        "ask" | "build" | "sprint" | "review" | "ops"
    )
}

pub(crate) fn description() -> String {
    format!(
        "Read Subfloor guides by topic or page#section. Cite the returned help link. Up to {LIMIT} calls per turn. No secrets."
    )
}

pub(crate) fn schema() -> Value {
    json!({"type":"object","properties":{"query":{"type":"string"}},
        "required":["query"],"additionalProperties":false})
}

pub(crate) fn lookup(args: &Value) -> Result<String, &'static str> {
    let query = args
        .as_object()
        .filter(|fields| fields.len() == 1)
        .and_then(|fields| fields.get("query"))
        .and_then(Value::as_str)
        .ok_or(ARGUMENTS)?;
    // The shared lookup enforces the 256-byte query and 4 KiB output limits.
    crate::docs::lookup(query)
}
