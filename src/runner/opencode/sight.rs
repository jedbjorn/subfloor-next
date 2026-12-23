//! Which models of a person's keys take pictures, read from OpenCode itself:
//! its own list of models, in the sandbox without key or network.
use super::{levels, profile};
use crate::{Config, runner::process, vault::accounts::Account};
use anyhow::{Context, Result};
use serde_json::Value;
use std::{
    collections::HashMap,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

type Sight = HashMap<String, bool>;
/// What a reading depends on: OpenCode's file and the listed models.
type Key = (u64, u64, i64, Vec<String>);
type Cache = HashMap<(String, String), (Key, Instant, Sight)>;

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);
static SINGLE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const TTL: Duration = Duration::from_secs(6 * 3600);
/// The first answers may come before OpenCode has its list.
const ASK: &str = "while :; do /h/opencode api GET /api/model; echo; sleep .3; done";

/// Whether `login`'s `<provider>/<model>` takes pictures. None: OpenCode does
/// not know the model or did not answer.
pub(crate) async fn sees(cfg: &Config, login: &str, model: &str) -> Option<bool> {
    let (provider, _) = model.split_once('/')?;
    let accounts = profile::accounts(login, None).await.ok()?;
    let account = accounts.iter().find(|a| a.id == provider)?;
    let binary = profile::binary(cfg).ok()?;
    let meta = binary.metadata().ok()?;
    let ids: Vec<String> = account.model_ids().collect();
    let key = (meta.ino(), meta.len(), meta.mtime(), ids);
    let place = (login.to_owned(), account.id.clone());
    let _single = SINGLE.lock().await;
    let cached = CACHE
        .lock()
        .expect("OpenCode sight")
        .get(&place)
        .filter(|(k, at, _)| *k == key && at.elapsed() < TTL)
        .map(|(_, _, sight)| sight.clone());
    let sight = match cached {
        Some(sight) => sight,
        None => {
            let sight =
                tokio::time::timeout(Duration::from_secs(15), read(&binary, account, &key.3))
                    .await
                    .ok()?
                    .inspect_err(|e| eprintln!("OpenCode did not list its models: {e:#}"))
                    .ok()?;
            CACHE
                .lock()
                .expect("OpenCode sight")
                .insert(place, (key, Instant::now(), sight.clone()));
            sight
        }
    };
    sight.get(model).copied()
}

async fn read(binary: &Path, account: &Account, ids: &[String]) -> Result<Sight> {
    let (_scratch, mut cmd) = levels::offline(binary, account, ids)?;
    cmd.args(["/bin/sh", "-c", ASK])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn()?;
    let _group = process::ProcessGroup(child.id().context("missing listing PID")? as i32);
    let output = child.stdout.take().context("no listing output")?;
    let mut lines = BufReader::new(output.take(32 * 1024 * 1024)).lines();
    while let Some(line) = lines.next_line().await? {
        if let Some(sight) = parse(&line, &account.id) {
            return Ok(sight);
        }
    }
    anyhow::bail!("no list")
}

/// None until the list holds this provider's models. OpenCode dates every
/// model it knows; for one it only has from our settings it assumes pictures,
/// so that one is left out.
fn parse(line: &str, provider: &str) -> Option<Sight> {
    let reply: Value = serde_json::from_str(line).ok()?;
    let mut own = reply["data"]
        .as_array()?
        .iter()
        .filter(|m| m["providerID"] == provider)
        .peekable();
    own.peek()?;
    Some(
        own.filter(|m| m["time"]["released"].as_i64().is_some_and(|at| at > 0))
            .filter_map(|m| {
                let takes = m["capabilities"]["input"].as_array()?;
                let sees = takes.iter().any(|kind| kind == "image");
                Some((format!("{provider}/{}", m["id"].as_str()?), sees))
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // As OpenCode 2.6.3 answers.
    #[test]
    fn a_model_opencode_does_not_know_is_left_out() {
        let empty = r#"{"location":{"directory":"/w"},"data":[]}"#;
        assert_eq!(parse(empty, "deepseek"), None);
        let list = serde_json::json!({"data":[
            {"id":"reader","providerID":"deepseek","time":{"released":1786579200000_i64},
             "capabilities":{"tools":true,"input":["text"],"output":["text"]}},
            {"id":"viewer","providerID":"deepseek","time":{"released":1797206400000_i64},
             "capabilities":{"tools":true,"input":["text","image"],"output":["text"]}},
            {"id":"own","providerID":"deepseek","time":{"released":0},
             "capabilities":{"tools":true,"input":["text","image"],"output":["text"]}},
            {"id":"other","providerID":"opencode","time":{"released":1797206400000_i64},
             "capabilities":{"tools":true,"input":["text","image"],"output":["text"]}},
        ]});
        let sight = parse(&list.to_string(), "deepseek").unwrap();
        assert_eq!(
            sight,
            Sight::from([
                ("deepseek/reader".into(), false),
                ("deepseek/viewer".into(), true)
            ])
        );
    }
}
