//! An ordered, fail-fast extension to the existing verification command.
//! Scripts stay in the assignment. Receipts contain only host observations.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const PRIMARY: &str = "Verification";
const INVALID: &str = "Use an ordered list of checks with a label and script for each.";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Check {
    pub label: String,
    pub script: String,
}

// Keep trusted process facts separate from untrusted command output.
// Normal review retains the log. Setup can show the end of a failed check.
pub(super) const SETUP_LOG: usize = 2048;

pub(super) fn setup_tail(text: &str) -> String {
    let tail = &text[text.ceil_char_boundary(text.len().saturating_sub(SETUP_LOG))..];
    let from = tail
        .rsplitn(9, '\n')
        .nth(8)
        .map_or(0, |rest| rest.len() + 1);
    tail[from..].trim().to_owned()
}

pub(super) fn changed_paths(paths: impl IntoIterator<Item = String>) -> String {
    let names = display_paths(paths);
    if names.is_empty() {
        "Project files changed.".into()
    } else {
        format!("Project files changed: {names}.")
    }
}

pub(super) fn new_paths(paths: impl IntoIterator<Item = String>) -> String {
    let names = display_paths(paths);
    if names.is_empty() {
        String::new()
    } else {
        format!("The check left new files in its temporary copy: {names}.")
    }
}

fn display_paths(paths: impl IntoIterator<Item = String>) -> String {
    paths.into_iter().take(5).map(|path| {
        let path: String = crate::vault::detect::box_output(&path).chars().take(240).collect();
        serde_json::Value::String(path).to_string()
    }).collect::<Vec<_>>().join(", ")
}

pub(super) struct Execution {
    pub passed: bool,
    pub code: Option<i64>,
    /// What the host says about the run, before the command's output.
    pub head: String,
    pub log: crate::full::Kept,
    pub note: String,
}

impl Execution {
    /// The result and what the agents read of the output. Passed or failed is
    /// the exit code's word, never a summary's.
    pub async fn report(self, files: Option<&crate::full::Files>, limit: usize) -> (bool, String) {
        let limit = limit.saturating_sub(self.head.len());
        let what = if self.passed {
            "a check that passed"
        } else {
            "a check that failed"
        };
        let log = self.log.show(files, what, limit).await;
        (self.passed, self.head + &log + if self.note.is_empty() { "" } else { "\n" } + &self.note)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Stop {
    ChangedFiles,
    Unavailable(i64),
    NotStarted,
}

impl Stop {
    pub fn error(self, detail: impl Into<String>) -> anyhow::Error {
        anyhow::Error::new(Stopped(self, detail.into(), String::new()))
    }

    pub fn with_output(self, detail: impl Into<String>, log: &str) -> anyhow::Error {
        anyhow::Error::new(Stopped(self, detail.into(), setup_tail(log)))
    }

    pub fn reason(error: &anyhow::Error) -> Option<Self> {
        error.downcast_ref::<Stopped>().map(|e| e.0)
    }

    pub fn output(error: &anyhow::Error) -> &str {
        error.downcast_ref::<Stopped>().map_or("", |e| e.2.as_str())
    }
}

#[derive(Debug)]
struct Stopped(Stop, String, String);

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for Stopped {}

fn parse(verify: &str, value: &Value) -> Result<Vec<Check>, &'static str> {
    let list = value.as_array().ok_or(INVALID)?;
    if list.len() > 12 {
        return Err("Add up to 12 checks after Verification.");
    }
    if !list.is_empty()
        && (verify.trim().is_empty() || verify.len() > 8192 || verify.contains('\0'))
    {
        return Err("Enter the saved check or remove the additional checks first.");
    }
    let mut names = vec![PRIMARY.to_lowercase(), "live drive".into()];
    let mut checks = vec![];
    for entry in list {
        // Serde also accepts positional arrays as structs. Require keys.
        if !entry.is_object() {
            return Err(INVALID);
        }
        let mut check: Check = serde_json::from_value(entry.clone()).map_err(|_| INVALID)?;
        let label = check.label.trim_matches(' ');
        if label.chars().count() > 40
            || !label.starts_with(char::is_alphanumeric)
            || !label
                .chars()
                .all(|c| c.is_alphanumeric() || " ._+-()/".contains(c))
        {
            return Err(
                "Use up to 40 characters per label. Start with a letter or digit and use letters, digits, spaces or ._+-()/.",
            );
        }
        let key = label.to_lowercase();
        if names.contains(&key) {
            return Err("Choose distinct labels. Verification and Live drive are reserved.");
        }
        names.push(key);
        if check.script.trim().is_empty()
            || check.script.len() > 8192
            || check
                .script
                .chars()
                .any(|c| (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
                    || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        {
            return Err(
                "Enter a nonempty script of up to 8192 bytes. Only tabs and line breaks are allowed as control characters.",
            );
        }
        check.label = label.into();
        check.script = check.script.trim().into();
        checks.push(check);
    }
    Ok(checks)
}

pub(crate) fn normalize(verify: &str, value: &Value) -> Result<Value, &'static str> {
    Ok(serde_json::json!(parse(verify, value)?))
}

pub(crate) fn labels(verify: &str, value: &Value) -> Result<Vec<String>, &'static str> {
    Ok(parse(verify, value)?.into_iter().map(|c| c.label).collect())
}

#[derive(Clone)]
pub(crate) struct Binding {
    pub app: crate::App,
    pub run: uuid::Uuid,
    pub list: Value,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Receipt {
    pub(super) label: String,
    tree: String,
    pub(crate) status: String,
    checked_ms: u64,
    duration_ms: Option<u64>,
}

pub(crate) struct Evidence {
    pub passed: bool,
    pub blocked: bool,
    pub checks: Vec<Receipt>,
    pub log: String,
}

pub(super) fn plan(verify: &str, value: &Value) -> Result<Vec<Check>> {
    let mut list = parse(verify, value).map_err(anyhow::Error::msg)?;
    list.insert(
        0,
        Check {
            label: PRIMARY.into(),
            script: verify.into(),
        },
    );
    Ok(list)
}

/// A check that failed on the candidate, run once more on what the candidate
/// starts from: whether it was red before the change.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct Before {
    pub(crate) label: String,
    pub(crate) red: bool,
}

/// The name of the nth check, counted from 1.
pub(super) fn label(binding: Option<&Binding>, n: usize) -> String {
    n.checked_sub(2)
        .and_then(|n| binding?.labels.get(n).cloned())
        .unwrap_or_else(|| PRIMARY.into())
}

// The enclosing dispatch owns the one deadline and cancellation boundary.
// Never start any command until the entire list has been validated.
pub(crate) async fn run<F: Future<Output = Result<(bool, String)>> + Send>(
    verify: &str,
    value: &Value,
    tree: &str,
    mut execute: impl FnMut(String, usize, usize) -> F,
    // Whether the checks after the nth still run when it failed.
    go_on: impl Fn(usize) -> bool,
) -> Result<Evidence> {
    let list = plan(verify, value)?;
    ensure!(
        list.len() > 1 && !tree.is_empty(),
        "Missing check list or candidate"
    );
    // Share the existing log budget fairly. Reserve space for the base and
    // tree IDs, headings and truncation markers, even on a noisy first step.
    // Each command's whole output is kept as a file.
    let limit = crate::full::WHOLE.min(60 * 1024 / list.len());
    let mut log = String::new();
    let mut checks = Vec::new();
    let mut passed = true;
    let mut blocked = false;
    let mut running = true;
    for (n, Check { label, script }) in list.into_iter().enumerate() {
        let mut duration_ms = None;
        let status = if running {
            let mut ok = false;
            let start = Instant::now();
            let result = execute(script, n + 1, limit).await;
            duration_ms = Some(start.elapsed().as_millis() as u64);
            let output = match result {
                Ok((good, output)) => {
                    ok = good;
                    output
                }
                Err(error) if error.is::<super::dev::MachineBusy>() => return Err(error),
                Err(error) => {
                    blocked = true;
                    error.to_string()
                }
            };
            passed &= ok;
            running = ok || (!blocked && go_on(n + 1));
            // full::Log already scanned each command before making this excerpt.
            let output = crate::vault::scrub::scrub_owned(output.replace('\0', "�"));
            log.push_str(&format!("\n{label}\n"));
            log.push_str(&output[..output.floor_char_boundary(limit.min(output.len()))]);
            if output.len() > limit {
                log.push_str("\n[output truncated]");
            }
            if ok {
                "passed"
            } else if blocked {
                "blocked"
            } else {
                "failed"
            }
        } else {
            "skipped"
        };
        checks.push(Receipt {
            label,
            tree: tree.into(),
            status: status.into(),
            checked_ms: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
            duration_ms,
        });
    }
    Ok(Evidence {
        passed,
        blocked,
        checks,
        log,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn malformed_bounds_never_start_even_the_primary_command() {
        for invalid in [
            json!([{"label":"Valid","script":"true"}, {"label":"Unknown","script":"true","enabled":false}]),
            json!([["Lint", "true"]]),
            json!([{"label":"Lint","script":"echo \u{202e}"}]),
            json!([{"label":"Live drive","script":"true"}]),
        ] {
            assert!(
                run(
                    "true",
                    &invalid,
                    "tree",
                    |_, _, _| async { panic!() },
                    |_| true
                )
                .await
                .is_err()
            );
        }
    }

    #[tokio::test]
    async fn noisy_commands_share_one_log_and_keep_the_final_result() {
        let list = json!([
            {"label":"Tests","script":"true"},
            {"label":"Lint","script":"true"},
            {"label":"Types","script":"true"},
            {"label":"Build","script":"false"}
        ]);
        let evidence =
            run(
                "true",
                &list,
                "tree",
                |script, _, _| async move {
                    Ok((script == "true", format!("\0{}", "語".repeat(30000))))
                },
                |_| false,
            )
            .await
            .unwrap();
        assert!(!evidence.passed && !evidence.blocked);
        assert!(evidence.log.len() < 64 * 1024 && !evidence.log.contains('\0'));
        assert_eq!(evidence.log.matches("[output truncated]").count(), 5);
        assert_eq!(evidence.checks[4].status, "failed");
    }

    #[tokio::test]
    async fn a_check_that_was_red_before_hides_none_of_the_next() {
        let list = json!([
            {"label":"Old","script":"false"},
            {"label":"New","script":"false"},
            {"label":"Lint","script":"true"}
        ]);
        let ran = async |red: usize| {
            let evidence = run(
                "true",
                &list,
                "tree",
                |script, _, _| async move { Ok((script == "true", String::new())) },
                |n| n <= red,
            )
            .await
            .unwrap();
            assert!(!evidence.passed);
            let states: Vec<_> = evidence.checks.into_iter().map(|c| c.status).collect();
            states.join(" ")
        };
        assert_eq!(ran(0).await, "passed failed skipped skipped");
        assert_eq!(ran(2).await, "passed failed failed skipped");
        assert_eq!(ran(3).await, "passed failed failed passed");
    }
}
