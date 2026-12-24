//! Bringing a machine's copy of a project's test files up to date: it gets
//! only what is new or changed, by SHA-256, and drops what is gone.

use std::{collections::HashSet, path::Path};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::{Project, Set};
use crate::runner::dev::Machine;

/// The list a machine gets: every file of the project, so that it keeps no
/// other, each marked with whether this work needs it.
fn list(set: &Set, send: &[String]) -> Result<Vec<u8>> {
    let wanted: HashSet<&str> = set.wanted.iter().map(|f| f.path.as_str()).collect();
    let files: Vec<Value> = set
        .files
        .iter()
        .map(|f| json!([f.path, f.size, f.sha256, wanted.contains(f.path.as_str())]))
        .collect();
    Ok(serde_json::to_vec(&json!({"files":files,"send":send}))?)
}

/// Sync a paired dev machine and name the folder it reads them from. `view`
/// keeps what checks see (`c`) apart from an agent's own commands (`a`).
pub(crate) async fn to_runner(
    state: &Path,
    machine: &Machine,
    name: &str,
    project: &Project,
    set: &Set,
    view: &str,
) -> Result<String> {
    let unreached = || format!("{name} did not get this project's test files");
    let reply = machine
        .sync_files(state, project.id, view, list(set, &[])?, &[])
        .await
        .with_context(unreached)?;
    if let Some(path) = ready(&reply) {
        return Ok(path);
    }
    ensure!(
        reply["room"] == true,
        "{name} has no room for this project's test files: {} to receive, {} free.",
        size(reply["needed"].as_u64().unwrap_or_default()),
        size(reply["free"].as_u64().unwrap_or_default())
    );
    let mut send = Vec::new();
    let mut objects = Vec::new();
    for sha256 in reply["missing"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let file = set
            .files
            .iter()
            .find(|f| f.sha256 == sha256)
            .with_context(unreached)?;
        send.push(sha256.to_owned());
        objects.push((project.object(sha256), u64::try_from(file.size)?));
    }
    let reply = machine
        .sync_files(state, project.id, view, list(set, &send)?, &objects)
        .await
        .with_context(unreached)?;
    ready(&reply).with_context(unreached)
}

fn ready(reply: &Value) -> Option<String> {
    (reply["ready"] == true)
        .then(|| reply["path"].as_str().map(str::to_owned))
        .flatten()
}

fn size(bytes: u64) -> String {
    let megabytes = bytes.div_ceil(1 << 20);
    if megabytes < 1024 {
        format!("{megabytes} MB")
    } else {
        format!("{:.1} GB", megabytes as f64 / 1024.)
    }
}
