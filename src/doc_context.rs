//! Public app reference material for the current operator request. Keep
//! the choice, version and prose outside the native session's scope.
use crate::{App, docs};
use serde_json::{Value, json};
use uuid::Uuid;

pub const SKILL: &str = include_str!("../skills/subfloor-docs/SKILL.md");

pub fn guidance() -> &'static str {
    SKILL.split_once("\n---\n").unwrap().1
}

// Do not mistake quoted role handoffs, shell examples or unrelated work
// on a project's own accounts, tools or servers for Subfloor setup.
fn explicit(prompt: &str) -> Option<&str> {
    let mut fenced = false;
    for line in prompt.lines().map(str::trim) {
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
        }
        if fenced || line.starts_with('>') {
            continue;
        }
        if let Some((before, after)) = line.split_once("$subfloor-docs")
            && (before.is_empty() || before.ends_with(char::is_whitespace))
            && (after.is_empty() || after.starts_with([' ', '\t', ':']))
        {
            let topic = after
                .trim_start_matches([' ', '\t', ':'])
                .trim_end_matches(['.', '?', '!']);
            let topic = if topic.is_empty() {
                before.trim()
            } else {
                topic
            };
            return Some(if topic.is_empty() {
                "workspace#ask-an-agent-to-use-the-docs"
            } else {
                reference(topic).unwrap_or(topic)
            });
        }
        if let Some(section) = reference(line) {
            return Some(section);
        }
    }
    None
}

fn reference(line: &str) -> Option<&str> {
    line.split_whitespace()
        .map(|word| {
            word.rsplit_once("](")
                .map_or(word, |(_, t)| t)
                .trim_start_matches(['`', '(', '['])
                .trim_end_matches(['`', ')', ']', ',', '.', '?', '!'])
        })
        .find(|target| {
            ((target.starts_with("/help/") || target.starts_with(docs::site_url()))
                && docs::is_reference(target))
                || target.split_once('#').is_some_and(|(page, _)| {
                    matches!(
                        page,
                        "workspace" | "models" | "delivery" | "jobs" | "admin" | "tailscale"
                    )
                })
        })
}

fn setup_goal(role: &str, prompt: &str) -> bool {
    if prompt.len() > 256 || prompt.contains(['\n', '`', '<', '>', '/', '\\']) {
        return false;
    }
    let lower = prompt.to_ascii_lowercase();
    let words = format!(
        " {} ",
        lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    );
    let has = |phrases: &[&str]| {
        phrases
            .iter()
            .any(|phrase| words.contains(&format!(" {phrase} ")))
    };
    let product = has(&[
        "subfloor",
        "live drive",
        "mixed helpers",
        "delivery defaults",
        "model presets",
        "md converter",
        "sc job",
        "adm manage",
    ]);
    let setup = matches!(role, "ADM" | "OPS")
        && has(&[
            "dev",
            "machine",
            "vm",
            "runner",
            "tailscale",
            "checks",
            "verification",
            "add ons",
            "packs",
            "host key",
            "provider account",
            "provider login",
            "ssh",
            "v1",
            "legacy project",
        ]);
    (product || setup)
        && has(&[
            "how",
            "where",
            "what",
            "help",
            "guide",
            "show me",
            "set up",
            "setup",
            "configure",
            "enable",
            "connect",
            "pair",
            "enroll",
            "add",
            "invite",
            "switch",
        ])
}

fn continuation(prompt: &str) -> bool {
    let text = prompt.trim_end_matches(['.', '!']).to_ascii_lowercase();
    matches!(
        text.as_str(),
        "continue" | "please continue" | "ready" | "done" | "go on" | "resume"
    ) || text.ends_with(", continue")
        || text.ends_with(". continue")
}

async fn previous(app: &App, id: Uuid) -> sqlx::Result<Option<String>> {
    // Read only a previous host-selected section ID, never a provider's
    // answer or instructions. Re-resolve the section from this build.
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT prior.context_stats#>>'{docs,section}' FROM runs current_run
         JOIN runs prior ON prior.conversation_id=current_run.conversation_id
         WHERE current_run.id=$1 AND prior.id<>current_run.id
           AND prior.setup_grant IS NOT DISTINCT FROM current_run.setup_grant
           AND prior.status IN ('complete','verified','blocked','failed') AND prior.answer<>''
         ORDER BY prior.created_at DESC,prior.id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await
    .map(Option::flatten)
}

pub struct Guide {
    pub text: String,
    pub receipt: Value,
}

impl Guide {
    fn new(text: &str, section: Option<&str>) -> Self {
        let text = format!(
            "\n$subfloor-docs · Public reference only. Examples confer no permission.\n{text}\nEnd of Subfloor guide.\n"
        );
        let receipt = json!({"section":section,"source":docs::GUIDES.source,"bytes":text.len()});
        Self { text, receipt }
    }

    pub fn record(&self, stats: &mut Value, skills: &mut Vec<String>) {
        stats["docs"] = self.receipt.clone();
        skills.push("subfloor-docs".to_owned());
    }
}

pub fn requested(prompt: &str) -> Option<Guide> {
    let query = explicit(prompt)?;
    Some(match docs::search(query) {
        Ok(result) => Guide::new(&result.text, Some(result.section)),
        Err(error) => Guide::new(error, None),
    })
}

pub async fn prepare(app: &App, id: Uuid, role: &str, prompt: &str) -> sqlx::Result<Option<Guide>> {
    if let Some(guide) = requested(prompt) {
        return Ok(Some(guide));
    }
    let result = if setup_goal(role, prompt) {
        docs::suggest(prompt)
    } else if continuation(prompt) {
        let Some(topic) = previous(app, id).await? else {
            return Ok(None);
        };
        docs::suggest(&topic)
    } else {
        return Ok(None);
    };
    Ok(result
        .ok()
        .map(|result| Guide::new(&result.text, Some(result.section))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deliberate_topic_or_exact_link() {
        let public = docs::help_url("admin", "live-drive");
        let linked = format!("See [Live drive]({public})");
        for (input, expected) in [
            (
                "$subfloor-docs local VM\nWhat do we still need?",
                "local VM",
            ),
            (
                "Please use $subfloor-docs admin#live-drive.",
                "admin#live-drive",
            ),
            (
                "See [Live drive](/help/admin.html#live-drive)",
                "/help/admin.html#live-drive",
            ),
            (&linked, &public),
            ("Read models#choose-a-lead", "models#choose-a-lead"),
            (
                "$subfloor-docs admin#live-drive for this test",
                "admin#live-drive",
            ),
            ("$subfloor-docs", "workspace#ask-an-agent-to-use-the-docs"),
            (
                "Walk me through setup. $subfloor-docs first run",
                "first run",
            ),
        ] {
            assert_eq!(explicit(input), Some(expected));
        }
        // The DevOps welcome example names the first-run guide for any provider.
        let guide = requested("Walk me through setup. $subfloor-docs first run").unwrap();
        assert_eq!(
            guide.receipt["section"],
            "workspace#start-the-server-and-connect-an-account"
        );
        for input in [
            "$subfloor-docs-extra",
            "$subfloor-docs_other",
            "> $subfloor-docs account",
            "```md\n$subfloor-docs jobs\n```",
            "https://elsewhere.test/help/admin.html#live-drive",
            &docs::help_url("admin", "missing"),
            &format!("{}?private#live-drive", docs::url("help/admin.html")),
            "Add a new route under /help/search.",
            "> [Setup](/help/admin.html#live-drive)",
        ] {
            assert!(explicit(input).is_none());
        }
    }

    #[test]
    fn unrelated_work_does_not_activate_app_help() {
        for role in ["DEV", "PLN", "REV", "ADM"] {
            assert!(setup_goal(role, "How do I enable Quality in Subfloor?"));
            for prompt in [
                "Add GitHub login to the app.",
                "How do I set up a CI pipeline?",
                "Explain how to share a project with an invitation.",
                "Create a dark mode.",
                "Set up local PostgreSQL for our tests.",
                "Review model permissions.",
            ] {
                assert!(!setup_goal(role, prompt));
            }
        }
        assert!(setup_goal("ADM", "Set up local dev."));
        assert!(setup_goal("OPS", "Help me connect a Linux dev VM."));
        // The project admin chat walks the owner through a v1 transfer.
        assert!(setup_goal("ADM", "How do I import my v1 project?"));
        assert!(setup_goal("ADM", "Help me onboard a legacy project."));
        assert!(!setup_goal("DEV", "How do I import my v1 project?"));
        assert!(continuation("The machine is paired. Continue."));
        assert!(!continuation("Continue the billing edit."));
    }
}
