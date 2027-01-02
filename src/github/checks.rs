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
    fn valid_issuer(&self) -> bool {
        (1..=9_007_199_254_740_991).contains(&self.issuer)
    }

    pub fn valid(&self) -> bool {
        self.valid_issuer()
            && (1..=160).contains(&self.name.len())
            && self.name.trim() == self.name
            && !self.name.chars().any(invisible)
    }
}

fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' |
            '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

#[derive(Serialize)]
pub(super) struct Check {
    #[serde(flatten)]
    key: Key,
    required: bool,
    state: &'static str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unselectable: bool,
}

impl Check {
    pub fn satisfied(&self) -> bool {
        !self.required || self.state == "success"
    }
}

fn conclusion(run: &Value) -> &'static str {
    match (run["status"].as_str(), run["conclusion"].as_str()) {
        (Some("completed"), Some("success" | "neutral" | "skipped")) => "success",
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
        ensure!(key.valid_issuer());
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
            unselectable: !key.valid(),
            key,
            required: false,
            state,
        });
    }
    Ok(list)
}

fn check_label(name: &str) -> String {
    crate::labels::single_line(&name.replace(invisible, " "))
}

/// The project's CI policy as the PR watcher reads it.
pub(super) struct Policy {
    pub ci: String,
    pub required: Vec<Key>,
}

impl Policy {
    /// Under Required only the sources of the selected checks are read.
    pub fn reads(&self, source: Source) -> bool {
        self.ci != "required" || self.required.iter().any(|k| k.source == source)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Pass,
    Fail,
    Cancelled,
    Pending,
}

/// A check run's outcome. Neutral and skipped pass, as on GitHub. Anything
/// not known, including stale, is still pending.
fn outcome(run: &Value) -> Outcome {
    match (run["status"].as_str(), run["conclusion"].as_str()) {
        (Some("completed"), Some("success" | "neutral" | "skipped")) => Outcome::Pass,
        (Some("completed"), Some("cancelled")) => Outcome::Cancelled,
        (
            Some("completed"),
            Some("failure" | "timed_out" | "action_required" | "startup_failure"),
        ) => Outcome::Fail,
        _ => Outcome::Pending,
    }
}

/// One check as the watcher saw it at a head.
pub(super) struct Seen {
    key: Key,
    id: u64,
    outcome: Outcome,
}

/// The distinct checks that can be selected in settings.
pub(super) fn keys(seen: &[Seen]) -> Vec<Key> {
    let mut keys: Vec<Key> = Vec::new();
    for s in seen {
        if s.key.valid() && !keys.contains(&s.key) {
            keys.push(s.key.clone());
        }
    }
    keys
}

/// Check runs for `head`, pinned to the repository, head and
/// issuer as `read` pins them. Anything off is an unreadable answer.
pub(super) fn seen_runs(repository: &str, head: &str, page: &Value) -> Result<Vec<Seen>> {
    let rows = page["check_runs"].as_array().context("missing list")?;
    let mut list = Vec::new();
    for row in rows {
        let id = row["id"].as_u64().context("missing ID")?;
        ensure!(
            row["head_sha"] == head
                && identifies(repository, &row["url"], &format!("check-runs/{id}"))
        );
        let key = Key {
            source: Source::Check,
            issuer: row["app"]["id"].as_u64().context("missing issuer")?,
            name: row["name"].as_str().context("missing name")?.into(),
        };
        ensure!(key.valid_issuer());
        list.push(Seen {
            key,
            id,
            outcome: outcome(row),
        });
    }
    Ok(list)
}

/// Commit statuses for `head`, newest first: only the latest per context counts.
pub(super) fn seen_statuses(repository: &str, head: &str, page: &Value) -> Result<Vec<Seen>> {
    let rows = page.as_array().context("missing list")?;
    let mut list: Vec<Seen> = Vec::new();
    for row in rows {
        let id = row["id"].as_u64().context("missing ID")?;
        ensure!(identifies(
            repository,
            &row["url"],
            &format!("statuses/{head}")
        ));
        let key = Key {
            source: Source::Status,
            issuer: row["creator"]["id"].as_u64().context("missing issuer")?,
            name: row["context"].as_str().context("missing name")?.into(),
        };
        ensure!(key.valid_issuer());
        if list.iter().any(|s| s.key == key) {
            continue;
        }
        let outcome = match row["state"].as_str() {
            Some("success") => Outcome::Pass,
            Some("failure" | "error") => Outcome::Fail,
            _ => Outcome::Pending,
        };
        list.push(Seen { key, id, outcome });
    }
    Ok(list)
}

/// What the checks at one head add up to.
#[derive(Debug, PartialEq)]
pub(super) struct Verdict {
    /// pending, red, green or none.
    pub state: &'static str,
    pub total: usize,
    pub done: usize,
    pub failing: Vec<String>,
}

/// The green rules. Cancelled, timed out, action required and startup
/// failure are red; a cancelled run replaced by a later run of the same name
/// is ignored; anything unknown is pending. With CI Required only the
/// selected checks count, and a selected check not reported yet is pending.
/// With CI Off or Advisory, no checks at all once `settled` means no CI.
/// A partial page can be red but never green.
pub(super) fn verdict(
    policy: &Policy,
    mut seen: Vec<Seen>,
    partial: bool,
    settled: bool,
) -> Verdict {
    let replaced = |s: &Seen, all: &[Seen]| {
        s.outcome == Outcome::Cancelled
            && all
                .iter()
                .any(|o| o.key == s.key && o.id > s.id && o.key.source == Source::Check)
    };
    let keep: Vec<bool> = seen.iter().map(|s| !replaced(s, &seen)).collect();
    let mut keep = keep.into_iter();
    seen.retain(|_| keep.next().unwrap_or(true));
    let mut counted: Vec<(String, Outcome)> = Vec::new();
    if policy.ci == "required" {
        for key in &policy.required {
            let matches: Vec<&Seen> = seen.iter().filter(|s| s.key == *key).collect();
            if matches.is_empty() {
                counted.push((key.name.clone(), Outcome::Pending));
            }
            counted.extend(matches.iter().map(|s| (s.key.name.clone(), s.outcome)));
        }
    } else {
        counted.extend(seen.iter().map(|s| (s.key.name.clone(), s.outcome)));
    }
    let failed = |o: &Outcome| matches!(o, Outcome::Fail | Outcome::Cancelled);
    let mut failing: Vec<String> = counted
        .iter()
        .filter(|(_, o)| failed(o))
        .map(|(name, _)| check_label(name))
        .collect();
    failing.sort();
    failing.dedup();
    failing.truncate(12);
    let total = counted.len();
    let done = counted
        .iter()
        .filter(|(_, o)| *o == Outcome::Pass || failed(o))
        .count();
    let state = if !failing.is_empty() {
        "red"
    } else if total == 0 {
        if settled && !partial {
            "none"
        } else {
            "pending"
        }
    } else if done == total && !partial {
        "green"
    } else {
        "pending"
    };
    Verdict {
        state,
        total,
        done,
        failing,
    }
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
                    unselectable: false,
                });
            }
        }
        // Match required checks by their GitHub names before cleaning receipt labels.
        for check in &mut rows {
            if check.unselectable {
                check.key.name = check_label(&check.key.name);
            }
        }
        list.append(&mut rows);
    }
    list.sort_by_key(|check| !check.required);
    (ci, list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const REPO: &str = "example/calculator";

    fn head() -> String {
        "a".repeat(40)
    }

    fn run(id: u64, name: &str, status: &str, conclusion: Option<&str>) -> Value {
        json!({"id": id, "name": name, "head_sha": head(), "app": {"id": 15368},
            "url": format!("https://api.github.com/repos/{REPO}/check-runs/{id}"),
            "status": status, "conclusion": conclusion})
    }

    fn runs(rows: Vec<Value>) -> Vec<Seen> {
        seen_runs(REPO, &head(), &json!({ "check_runs": rows })).unwrap()
    }

    fn open() -> Policy {
        Policy {
            ci: "advisory".into(),
            required: vec![],
        }
    }

    fn key(source: Source, issuer: u64, name: &str) -> Key {
        Key {
            source,
            issuer,
            name: name.into(),
        }
    }

    #[test]
    fn red_covers_every_failed_conclusion() {
        for conclusion in [
            "failure",
            "timed_out",
            "cancelled",
            "action_required",
            "startup_failure",
        ] {
            let v = verdict(
                &open(),
                runs(vec![run(1, "Tests", "completed", Some(conclusion))]),
                false,
                false,
            );
            assert_eq!(v.state, "red", "{conclusion}");
            assert_eq!(v.failing, ["Tests"]);
        }
        for conclusion in ["success", "neutral", "skipped"] {
            let check = run(1, "Tests", "completed", Some(conclusion));
            assert_eq!(super::conclusion(&check), "success");
            let v = verdict(&open(), runs(vec![check]), false, false);
            assert_eq!((v.state, v.total, v.done), ("green", 1, 1), "{conclusion}");
        }
    }

    #[test]
    fn unknown_is_pending_and_counts_n_of_m() {
        let v = verdict(
            &open(),
            runs(vec![
                run(1, "Tests", "completed", Some("success")),
                run(2, "Lint", "in_progress", None),
                run(3, "Build", "completed", Some("stale")),
                run(4, "Docs", "mystery", None),
            ]),
            false,
            true,
        );
        assert_eq!(
            v,
            Verdict {
                state: "pending",
                total: 4,
                done: 1,
                failing: vec![]
            }
        );
    }

    #[test]
    fn a_rerun_is_one_check_to_choose() {
        let seen = runs(vec![
            run(5, "Tests", "completed", Some("cancelled")),
            run(9, "Tests", "in_progress", None),
            run(7, "Lint", "completed", Some("success")),
        ]);
        let names: Vec<_> = keys(&seen).into_iter().map(|k| k.name).collect();
        assert_eq!(names, ["Tests", "Lint"]);
    }

    #[test]
    fn unusual_names_count_without_becoming_choices() {
        let mut seen = runs(vec![
            run(1, "Example tests", "completed", Some("success")),
            run(2, &"example".repeat(24), "completed", Some("success")),
        ]);
        seen.extend(
            seen_statuses(
                REPO,
                &head(),
                &json!([{
                    "id": 1, "state": "failure", "context": "Example\u{202e}\n status",
                    "creator": {"id": 24},
                    "url": format!("https://api.github.com/repos/{REPO}/statuses/{}", head())
                }]),
            )
            .unwrap(),
        );
        let names: Vec<_> = keys(&seen).into_iter().map(|k| k.name).collect();
        assert_eq!(names, ["Example tests"]);
        let v = verdict(&open(), seen, false, false);
        assert_eq!((v.state, v.total, v.done), ("red", 3, 3));
        assert_eq!(v.failing, ["Example status"]);
    }

    #[test]
    fn a_cancelled_run_replaced_by_a_later_one_is_ignored() {
        let v = verdict(
            &open(),
            runs(vec![
                run(5, "Tests", "completed", Some("cancelled")),
                run(9, "Tests", "completed", Some("success")),
            ]),
            false,
            false,
        );
        assert_eq!((v.state, v.total), ("green", 1));
        // A later cancelled run is not replaced by an earlier success.
        let v = verdict(
            &open(),
            runs(vec![
                run(9, "Tests", "completed", Some("cancelled")),
                run(5, "Tests", "completed", Some("success")),
            ]),
            false,
            false,
        );
        assert_eq!(v.state, "red");
    }

    #[test]
    fn no_checks_settles_as_none_only_without_required_ci() {
        assert_eq!(verdict(&open(), vec![], false, false).state, "pending");
        assert_eq!(verdict(&open(), vec![], false, true).state, "none");
        assert_eq!(verdict(&open(), vec![], true, true).state, "pending");
        let off = Policy {
            ci: "off".into(),
            required: vec![],
        };
        assert_eq!(verdict(&off, vec![], false, true).state, "none");
        let required = Policy {
            ci: "required".into(),
            required: vec![key(Source::Check, 15368, "Tests")],
        };
        let v = verdict(&required, vec![], false, true);
        assert_eq!((v.state, v.total, v.done), ("pending", 1, 0));
    }

    #[test]
    fn required_counts_only_the_selected_checks() {
        let required = Policy {
            ci: "required".into(),
            required: vec![key(Source::Check, 15368, "Tests")],
        };
        let rows = || {
            runs(vec![
                run(1, "Tests", "completed", Some("success")),
                run(2, "Lint", "completed", Some("failure")),
            ])
        };
        let v = verdict(&required, rows(), false, false);
        assert_eq!((v.state, v.total, v.done), ("green", 1, 1));
        assert_eq!(verdict(&open(), rows(), false, false).failing, ["Lint"]);
        // Another app's check of the same name does not count.
        let other = Policy {
            ci: "required".into(),
            required: vec![key(Source::Check, 11, "Tests")],
        };
        assert_eq!(verdict(&other, rows(), false, false).state, "pending");
        assert!(required.reads(Source::Check) && !required.reads(Source::Status));
        assert!(open().reads(Source::Status));
        // A partial page can't be green.
        assert_eq!(verdict(&required, rows(), true, false).state, "pending");
    }

    #[test]
    fn statuses_keep_the_newest_per_context() {
        let status = |id: u64, state: &str| {
            json!({"id": id, "state": state, "context": "Lint", "creator": {"id": 24},
                "url": format!("https://api.github.com/repos/{REPO}/statuses/{}", head())})
        };
        let seen = seen_statuses(
            REPO,
            &head(),
            &json!([status(2, "failure"), status(1, "success")]),
        )
        .unwrap();
        let v = verdict(&open(), seen, false, false);
        assert_eq!((v.state, v.total), ("red", 1));
        let error = seen_statuses(REPO, &head(), &json!([status(3, "error")])).unwrap();
        assert_eq!(verdict(&open(), error, false, false).state, "red");
        let foreign = json!([{"id": 1, "state": "success", "context": "Lint", "creator": {"id": 24},
            "url": format!("https://api.github.com/repos/other/repo/statuses/{}", head())}]);
        assert!(seen_statuses(REPO, &head(), &foreign).is_err());
    }

    #[test]
    fn runs_are_pinned_to_the_head_and_repository() {
        let mut moved = run(1, "Tests", "completed", Some("success"));
        moved["head_sha"] = json!("b".repeat(40));
        assert!(seen_runs(REPO, &head(), &json!({ "check_runs": [moved] })).is_err());
        let mut foreign = run(1, "Tests", "completed", Some("success"));
        foreign["url"] = json!("https://api.github.com/repos/other/repo/check-runs/1");
        assert!(seen_runs(REPO, &head(), &json!({ "check_runs": [foreign] })).is_err());
    }
}
