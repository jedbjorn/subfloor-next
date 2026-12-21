use super::broker::{Read, Repository, identifies};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Source {
    Check,
    Status,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Key {
    source: Source,
    issuer: u64,
    name: String,
}

impl Key {
    pub fn valid(&self) -> bool {
        (1..=9_007_199_254_740_991).contains(&self.issuer)
            && (1..=160).contains(&self.name.len())
            && self.name.trim() == self.name
            && !self.name.chars().any(|c| {
                c.is_control()
                    || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' |
                    '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
            })
    }
}

#[derive(Serialize)]
pub(super) struct Check {
    #[serde(flatten)]
    key: Key,
    required: bool,
    state: &'static str,
}

impl Check {
    pub fn satisfied(&self) -> bool {
        !self.required || self.state == "success"
    }
}

fn conclusion(run: &Value) -> &'static str {
    match (run["status"].as_str(), run["conclusion"].as_str()) {
        (Some("completed"), Some("success")) => "success",
        (
            Some("completed"),
            Some("failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure"),
        ) => "failure",
        (Some("queued" | "in_progress" | "waiting" | "requested" | "pending"), None) => "pending",
        _ => "unknown",
    }
}

async fn read(repo: &Repository<'_>, head: &str, source: Source) -> Result<Vec<Check>> {
    let checks = source == Source::Check;
    let page = repo
        .get(if checks {
            Read::Checks(head)
        } else {
            Read::Statuses(head)
        })
        .await?;
    let rows = if checks { &page["check_runs"] } else { &page };
    let rows = rows.as_array().context("missing list")?;
    ensure!(rows.len() < 100);
    if checks {
        ensure!(page["total_count"].as_u64() == Some(rows.len() as u64));
    }
    let mut list: Vec<Check> = Vec::new();
    for row in rows {
        let id = row["id"].as_u64().context("missing ID")?;
        let (issuer, name, mut state) = if checks {
            ensure!(
                row["head_sha"] == head
                    && identifies(repo.name, &row["url"], &format!("check-runs/{id}"))
            );
            (&row["app"]["id"], &row["name"], conclusion(row))
        } else {
            // The status resource URL identifies both the repo and the SHA.
            ensure!(identifies(
                repo.name,
                &row["url"],
                &format!("statuses/{head}")
            ));
            let state = match row["state"].as_str() {
                Some("success") => "success",
                Some("failure" | "error") => "failure",
                Some("pending") => "pending",
                _ => "unknown",
            };
            (&row["creator"]["id"], &row["context"], state)
        };
        let key = Key {
            source,
            issuer: issuer.as_u64().context("missing issuer")?,
            name: name.as_str().context("missing name")?.into(),
        };
        ensure!(key.valid());
        // GitHub returns statuses newest first. Only the latest update to one
        // context counts. Different authors or spelling make it ambiguous.
        // Check runs already use filter=latest. Multiple hits are inconclusive.
        if let Some(previous) = list.iter_mut().find(|c| c.key == key) {
            if checks {
                previous.state = "ambiguous";
            }
            continue;
        }
        if !checks {
            for other in &mut list {
                if other.key.name.eq_ignore_ascii_case(&key.name) {
                    other.state = "ambiguous";
                    state = "ambiguous";
                }
            }
        }
        list.push(Check {
            key,
            required: false,
            state,
        });
    }
    Ok(list)
}

pub(super) async fn collect(
    repo: &Repository<'_>,
    head: &str,
    required: &[Key],
) -> (&'static str, Vec<Check>) {
    let mut ci = "complete";
    let mut list = Vec::new();
    for source in [Source::Check, Source::Status] {
        let results = read(repo, head, source).await;
        let absent = if results.is_err() {
            ci = "incomplete";
            "unknown"
        } else {
            "missing"
        };
        let mut rows = results.unwrap_or_default();
        for key in required.iter().filter(|k| k.source == source) {
            if let Some(item) = rows.iter_mut().find(|c| c.key == *key) {
                item.required = true;
            } else {
                rows.push(Check {
                    key: key.clone(),
                    required: true,
                    state: absent,
                });
            }
        }
        list.append(&mut rows);
    }
    list.sort_by_key(|check| !check.required);
    (ci, list)
}
