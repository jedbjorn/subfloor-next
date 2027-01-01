//! Settings-level notifications for the navigation drawer. Each source hands
//! over plain facts (status words, expiry times); every threshold lives here.
//! Polled by the web app, so sources must answer from cheap reads or caches.
use crate::{
    Api, App,
    auth::{LOCAL, LocalConnection, Operator},
    evidence,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, Query, State},
    routing::get,
};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/attention", get(list))
        .route("/api/projects/{id}/activity", get(page))
}

const DAY: i64 = 86_400;
/// A Claude sign-in this close to its end turns amber.
const SIGN_IN_WARN: i64 = 7 * DAY;
/// A vault entry this close to its expiry turns amber.
const VAULT_WARN: i64 = 14 * DAY;
/// Files of a feature this close to their deletion turn amber.
const EVIDENCE_WARN: i64 = 3 * DAY;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Level {
    Amber,
    Red,
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Item {
    area: &'static str,
    source: &'static str,
    level: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    until: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<Uuid>,
    /// When the condition began, for "since 14:02".
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<i64>,
    /// The feature whose files will be deleted, and what they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    evidence: Option<evidence::Due>,
}

/// Red within a day of `until` (or past it), amber within `warn`.
fn countdown(until: i64, now: i64, warn: i64) -> Option<Level> {
    let left = until - now;
    if left <= DAY {
        Some(Level::Red)
    } else if left <= warn {
        Some(Level::Amber)
    } else {
        None
    }
}

/// The owner's own sign-ins: any break is red. A member's fresh profile starts
/// signed out and they may only use OpenCode, so only a nearing end counts.
fn claude_level(status: &str, expires: Option<i64>, now: i64, owner: bool) -> Option<Level> {
    match status {
        "connected" => expires.and_then(|at| countdown(at, now, SIGN_IN_WARN)),
        "disconnected" | "unavailable" if owner => Some(Level::Red),
        _ => None,
    }
}

/// Codex and GitHub: only an installed CLI that is signed out. Not installed
/// ("missing") means the owner does not use it.
fn cli_level(status: Option<&str>, owner: bool, level: Level) -> Option<Level> {
    (owner && status == Some("disconnected")).then_some(level)
}

fn connection_items(accounts: &crate::connections::Accounts, now: i64, owner: bool) -> Vec<Item> {
    let item = |source, level, until| Item {
        area: "connections",
        source,
        level,
        until,
        project: None,
        since: None,
        evidence: None,
    };
    let mut items = Vec::new();
    if let Some(level) = claude_level(accounts.claude, accounts.claude_expires, now, owner) {
        items.push(item("claude-sign-in", level, accounts.claude_expires));
    }
    if let Some(level) = cli_level(Some(accounts.codex), owner, Level::Amber) {
        items.push(item("codex-sign-in", level, None));
    }
    if let Some(level) = cli_level(accounts.github, owner, Level::Red) {
        items.push(item("github-sign-in", level, None));
    }
    items
}

fn vault_items(locked: bool, entries: &[crate::vault::Notice], now: i64) -> Vec<Item> {
    let mut items = Vec::new();
    if locked {
        items.push(Item {
            area: "vault",
            source: "vault-locked",
            level: Level::Red,
            until: None,
            project: None,
            since: None,
            evidence: None,
        });
    }
    for entry in entries {
        let area = if entry.project_id.is_some() {
            "tokens"
        } else {
            "vault"
        };
        let item = |source, level, until| Item {
            area,
            source,
            level,
            until,
            project: entry.project_id,
            since: None,
            evidence: None,
        };
        if entry.rejected {
            items.push(item("vault-rejected", Level::Red, None));
        }
        if entry.unreadable && !locked {
            items.push(item("vault-unreadable", Level::Red, None));
        }
        if let Some(at) = entry.expires_at
            && let Some(level) = countdown(at, now, VAULT_WARN)
        {
            items.push(item("vault-expiry", level, Some(at)));
        }
        // Your own reminder, so never red: the key still works.
        if entry.rotate {
            items.push(item("vault-rotate", Level::Amber, None));
        }
    }
    items
}

/// A research client the owner chose but research cannot use (key missing,
/// rejected or locked away). Amber: research waits, nothing else breaks.
fn research_items(not_ready: bool) -> Vec<Item> {
    if !not_ready {
        return vec![];
    }
    vec![Item {
        area: "research",
        source: "research-not-ready",
        level: Level::Amber,
        until: None,
        project: None,
        since: None,
        evidence: None,
    }]
}

/// What waits for the owner in DevOps itself: a connection to approve, or a
/// question it asked.
fn devops_items(approvals: i64, questions: i64) -> Vec<Item> {
    [
        ("trust-approval", approvals),
        ("devops-question", questions),
    ]
    .into_iter()
    .filter(|(_, n)| *n > 0)
    .map(|(source, _)| Item {
        area: "devops",
        source,
        level: Level::Amber,
        until: None,
        project: None,
        since: None,
        evidence: None,
    })
    .collect()
}

/// One actionable issue per box, without project or machine details.
fn box_items(reasons: &[String]) -> Vec<Item> {
    reasons
        .iter()
        .map(|reason| Item {
            area: "server",
            source: match reason.as_str() {
                "credentials" => "test-box-credentials",
                "access" | "setup" | "capability" => "test-box-setup",
                "unknown" | "reset_failed" | "no_answer" | "no_client" | "not_let_in" => {
                    "test-box-reset"
                }
                _ => "test-box-changes",
            },
            level: Level::Red,
            until: None,
            project: None,
            since: None,
            evidence: None,
        })
        .collect()
}

/// Pull requests the host opened that GitHub won't answer for: red when
/// access is lost (watching stopped until someone acts), amber while GitHub
/// is unreachable or rate limited (it retries on its own).
fn github_items(rows: &[(Uuid, String, i64)]) -> Vec<Item> {
    rows.iter()
        .filter_map(|(project, class, since)| {
            let (source, level) = match class.as_str() {
                "access_lost" => ("github-access-lost", Level::Red),
                "unreachable" => ("github-unreachable", Level::Amber),
                "rate_limited" => ("github-rate-limited", Level::Amber),
                _ => return None,
            };
            Some(Item {
                area: "github",
                source,
                level,
                until: None,
                project: Some(*project),
                since: Some(*since),
                evidence: None,
            })
        })
        .collect()
}

/// A secret reached an agent: red until someone handles it. One item per
/// finding, so the badge counts them.
fn exposure_items(rows: &[(Option<Uuid>, i64)]) -> Vec<Item> {
    rows.iter()
        .map(|&(project, since)| Item {
            area: "exposure",
            source: "secret-exposed",
            level: Level::Red,
            until: None,
            project,
            since: Some(since),
            evidence: None,
        })
        .collect()
}

/// Amber: the installed version keeps working while an add-on component
/// waits for the owner's Use, cannot be downloaded or was not installed, or
/// while a newer version of the server itself is available.
fn component_items(sources: &[&'static str]) -> Vec<Item> {
    sources
        .iter()
        .map(|&source| Item {
            area: "server",
            source,
            level: Level::Amber,
            until: None,
            project: None,
            since: None,
            evidence: None,
        })
        .collect()
}

/// Evidence media about to be deleted: a reminder three days before, and a
/// second one, red, a day before. One per feature, for the person whose
/// files they are.
fn evidence_items(due: Vec<evidence::Due>, now: i64) -> Vec<Item> {
    due.into_iter()
        .filter_map(|due| {
            Some(Item {
                area: "evidence",
                source: "evidence-expiry",
                level: countdown(due.until, now, EVIDENCE_WARN)?,
                until: Some(due.until),
                project: Some(due.project),
                since: None,
                evidence: Some(due),
            })
        })
        .collect()
}

pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
) -> Api {
    // Already read in one batch for all projects. The switcher uses the
    // same authorized facts as Chats, independently of the header roll-up.
    let activity = activity(&app, &login, None, None, 0).await?;
    Ok(Json(
        json!({ "items": items(&app, &login, local).await, "activity": activity }),
    ))
}

#[derive(serde::Deserialize)]
struct ActivityPage {
    state: String,
    offset: u32,
}

/// A deliberate next/previous click reads only this authorized group.
/// A hover, focus or first tap always uses the existing drawer snapshot.
async fn page(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Query(page): Query<ActivityPage>,
) -> Api {
    crate::api::access(&app, project, &login, false).await?;
    if !matches!(
        page.state.as_str(),
        "needs" | "result" | "running" | "paused" | "queued" | "failed"
    ) || !page.offset.is_multiple_of(100)
    {
        return Err(crate::bad("Choose an activity group and page."));
    }
    let mut groups = activity(&app, &login, Some(project), Some(&page.state), page.offset).await?;
    Ok(Json(groups[project.to_string()][&page.state].take()))
}

async fn activity(
    app: &App,
    login: &str,
    project: Option<Uuid>,
    state: Option<&str>,
    offset: u32,
) -> Api<serde_json::Value> {
    Ok(sqlx::query_scalar(include_str!("api/project_activity.sql"))
        .bind(login)
        .bind(project)
        .bind(state)
        .bind(i64::from(offset))
        .fetch_one(&app.db)
        .await?)
}

/// What needs attention for this caller, as the bell shows it.
pub(crate) async fn items(app: &App, login: &str, local: bool) -> Vec<Item> {
    let owner = login == LOCAL;
    let mut items = Vec::new();
    if let Some(accounts) = crate::connections::accounts(app, login, local).await {
        items.extend(connection_items(&accounts, now(), owner));
    }
    // Each person's own keys. Only the owner can act on a locked vault.
    if let Some((locked, entries)) = crate::vault::notices(login).await {
        let own = vault_items(locked, &entries, now()).into_iter();
        items.extend(own.filter(|i| owner || i.source != "vault-locked"));
    }
    // Only the owner can change the web switch. A member without the key it
    // needs sees that in Research, not as a badge.
    if owner && let Ok(status) = crate::research::settings::status(&app.db, login).await {
        items.extend(research_items(status.not_ready().is_some()));
    }
    // Test boxes are the owner's; members see a box's state on its card.
    if owner && let Ok(reasons) = crate::environments::boxes::looks(app).await {
        items.extend(box_items(&reasons));
    }
    if owner
        && let Ok((approvals, questions)) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE kind='trust'),count(*) FILTER (WHERE level='you')
             FROM waiting WHERE login=$1 AND role='OPS' AND project_id IS NULL AND kind<>'message'",
        )
        .bind(login)
        .fetch_one(&app.db)
        .await
    {
        items.extend(devops_items(approvals, questions));
    }
    // Add-on components are kept by the host; only the owner can act on them.
    if owner && let Ok(sources) = crate::components::attention(app).await {
        items.extend(component_items(&sources));
    }
    // Pull requests GitHub won't answer for, to project admins and openers.
    if let Ok(rows) = crate::github::watch::attention(&app.db, login).await {
        items.extend(github_items(&rows));
    }
    // Secrets seen in an agent's context, to whoever may see the finding.
    match crate::exposure::attention(&app.db, login).await {
        Ok(rows) => items.extend(exposure_items(&rows)),
        Err(e) => eprintln!(
            "Exposure findings unavailable: {}",
            crate::exposure::short(&e)
        ),
    }
    // Screenshots and videos of finished work, before they are deleted.
    match evidence::due(&app.db, login).await {
        Ok(rows) => items.extend(evidence_items(rows, now())),
        Err(e) => eprintln!("Could not check evidence dates: {e}"),
    }
    // A newer version of this server, once per version, for the owner only.
    if owner && let Some(source) = crate::server_update::attention(app).await {
        items.extend(component_items(&[source]));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{connections::Accounts, vault::Notice};

    const NOW: i64 = 1_800_000_000;
    const HOUR: i64 = 3600;

    fn accounts(claude: &'static str, expires: Option<i64>) -> Accounts {
        Accounts {
            codex: "connected",
            claude,
            claude_expires: expires,
            github: Some("connected"),
        }
    }
    fn levels(items: &[Item]) -> Vec<(&'static str, &'static str, Level)> {
        items.iter().map(|i| (i.area, i.source, i.level)).collect()
    }

    #[test]
    fn evidence_is_announced_three_days_and_one_day_before() {
        let due = |left: i64| evidence::Due {
            project: Uuid::nil(),
            feature: Uuid::nil(),
            number: 12,
            title: "Totals".into(),
            until: NOW + left,
            files: 2,
            bytes: 10,
        };
        let level = |left| {
            evidence_items(vec![due(left)], NOW)
                .first()
                .map(|i| i.level)
        };
        assert_eq!(level(3 * DAY + 1), None);
        assert_eq!(level(3 * DAY), Some(Level::Amber));
        assert_eq!(level(DAY + 1), Some(Level::Amber));
        assert_eq!(level(DAY), Some(Level::Red));
        assert_eq!(level(HOUR), Some(Level::Red));
    }

    #[test]
    fn devops_waits_show_once_each() {
        assert!(devops_items(0, 0).is_empty());
        assert_eq!(
            levels(&devops_items(2, 3)),
            [
                ("devops", "trust-approval", Level::Amber),
                ("devops", "devops-question", Level::Amber)
            ]
        );
    }

    #[test]
    fn claude_sign_in_thresholds() {
        let at = |left: i64| claude_level("connected", Some(NOW + left), NOW, true);
        assert_eq!(at(8 * DAY), None);
        assert_eq!(at(7 * DAY + 1), None);
        assert_eq!(at(7 * DAY), Some(Level::Amber));
        assert_eq!(at(3 * DAY), Some(Level::Amber));
        assert_eq!(at(DAY + 1), Some(Level::Amber));
        assert_eq!(at(DAY), Some(Level::Red));
        assert_eq!(at(12 * HOUR), Some(Level::Red));
        assert_eq!(at(0), Some(Level::Red));
        assert_eq!(at(-DAY), Some(Level::Red), "lapsed");
        assert_eq!(claude_level("connected", None, NOW, true), None);
        assert_eq!(
            claude_level("disconnected", None, NOW, true),
            Some(Level::Red)
        );
        assert_eq!(
            claude_level("unavailable", None, NOW, true),
            Some(Level::Red)
        );
        assert_eq!(claude_level("missing", None, NOW, true), None);
        // Members: only their own nearing end.
        assert_eq!(claude_level("disconnected", None, NOW, false), None);
        assert_eq!(
            claude_level("connected", Some(NOW + 3 * DAY), NOW, false),
            Some(Level::Amber)
        );
    }

    #[test]
    fn connection_items_cover_each_cli() {
        assert!(connection_items(&accounts("connected", None), NOW, true).is_empty());
        let soon = connection_items(&accounts("connected", Some(NOW + 3 * DAY)), NOW, true);
        assert_eq!(
            soon,
            vec![Item {
                area: "connections",
                source: "claude-sign-in",
                level: Level::Amber,
                until: Some(NOW + 3 * DAY),
                project: None,
                since: None,
                evidence: None,
            }]
        );
        let mut out = accounts("connected", None);
        out.codex = "disconnected";
        out.github = Some("disconnected");
        assert_eq!(
            levels(&connection_items(&out, NOW, true)),
            vec![
                ("connections", "codex-sign-in", Level::Amber),
                ("connections", "github-sign-in", Level::Red)
            ]
        );
        assert!(connection_items(&out, NOW, false).is_empty());
        out.codex = "missing";
        out.github = None;
        assert!(connection_items(&out, NOW, true).is_empty());
    }

    #[test]
    fn vault_thresholds() {
        let entry = |left: Option<i64>| Notice {
            project_id: None,
            expires_at: left.map(|l| NOW + l),
            rotate: false,
            rejected: false,
            unreadable: false,
        };
        let one = |left| levels(&vault_items(false, &[entry(Some(left))], NOW));
        assert_eq!(one(15 * DAY), vec![]);
        assert_eq!(one(14 * DAY), vec![("vault", "vault-expiry", Level::Amber)]);
        assert_eq!(one(5 * DAY), vec![("vault", "vault-expiry", Level::Amber)]);
        assert_eq!(one(DAY), vec![("vault", "vault-expiry", Level::Red)]);
        assert_eq!(
            one(-DAY),
            vec![("vault", "vault-expiry", Level::Red)],
            "past"
        );
        assert!(vault_items(false, &[entry(None)], NOW).is_empty());
        let due = Notice {
            rotate: true,
            ..entry(None)
        };
        assert_eq!(
            levels(&vault_items(false, &[due], NOW)),
            vec![("vault", "vault-rotate", Level::Amber)]
        );
        let rejected = Notice {
            rejected: true,
            ..entry(None)
        };
        assert_eq!(
            levels(&vault_items(false, &[rejected], NOW)),
            vec![("vault", "vault-rejected", Level::Red)]
        );
        let unreadable = Notice {
            unreadable: true,
            ..entry(None)
        };
        assert_eq!(
            levels(&vault_items(false, &[unreadable], NOW)),
            vec![("vault", "vault-unreadable", Level::Red)]
        );
        // Locked covers every unreadable entry with one item.
        let unreadable = Notice {
            unreadable: true,
            ..entry(None)
        };
        assert_eq!(
            levels(&vault_items(true, &[unreadable], NOW)),
            vec![("vault", "vault-locked", Level::Red)]
        );
        let project = Uuid::nil();
        let scoped = Notice {
            project_id: Some(project),
            ..entry(Some(5 * DAY))
        };
        let items = vault_items(false, &[scoped], NOW);
        assert_eq!(items[0].area, "tokens");
        assert_eq!(items[0].project, Some(project));
    }

    #[test]
    fn research_not_ready_is_amber() {
        assert!(research_items(false).is_empty());
        assert_eq!(
            levels(&research_items(true)),
            vec![("research", "research-not-ready", Level::Amber)]
        );
        assert_eq!(research_items(true)[0].project, None);
    }

    #[test]
    fn test_boxes_needing_a_look_are_red() {
        let reasons = [
            "changes",
            "credentials",
            "unreachable",
            "unknown",
            "reset_failed",
            "access",
            "setup",
            "capability",
        ]
        .map(String::from);
        assert_eq!(
            levels(&box_items(&reasons)),
            vec![
                ("server", "test-box-changes", Level::Red),
                ("server", "test-box-credentials", Level::Red),
                ("server", "test-box-changes", Level::Red),
                ("server", "test-box-reset", Level::Red),
                ("server", "test-box-reset", Level::Red),
                ("server", "test-box-setup", Level::Red),
                ("server", "test-box-setup", Level::Red),
                ("server", "test-box-setup", Level::Red)
            ]
        );
        assert!(box_items(&[]).is_empty());
    }

    #[test]
    fn add_on_components_are_amber() {
        assert_eq!(
            levels(&component_items(&["addon-update", "addon-download"])),
            vec![
                ("server", "addon-update", Level::Amber),
                ("server", "addon-download", Level::Amber)
            ]
        );
        assert!(component_items(&[]).is_empty());
    }

    #[test]
    fn github_watch_items_name_the_cause_and_since_when() {
        let project = Uuid::nil();
        let rows = [
            (project, "access_lost".to_owned(), NOW - HOUR),
            (project, "unreachable".to_owned(), NOW - 2 * HOUR),
            (project, "rate_limited".to_owned(), NOW),
            (project, "other".to_owned(), NOW),
        ];
        let items = github_items(&rows);
        assert_eq!(
            levels(&items),
            vec![
                ("github", "github-access-lost", Level::Red),
                ("github", "github-unreachable", Level::Amber),
                ("github", "github-rate-limited", Level::Amber)
            ]
        );
        assert_eq!(items[1].since, Some(NOW - 2 * HOUR));
        assert_eq!(items[0].project, Some(project));
        let text = serde_json::to_string(&items[0]).unwrap();
        assert_eq!(
            text,
            format!(
                r#"{{"area":"github","source":"github-access-lost","level":"red","project":"{project}","since":{}}}"#,
                NOW - HOUR
            )
        );
    }

    #[test]
    fn exposure_findings_are_red_one_each() {
        let project = Uuid::nil();
        let items = exposure_items(&[(Some(project), NOW), (None, NOW - HOUR)]);
        assert_eq!(
            levels(&items),
            vec![
                ("exposure", "secret-exposed", Level::Red),
                ("exposure", "secret-exposed", Level::Red)
            ]
        );
        assert_eq!((items[0].project, items[1].project), (Some(project), None));
        assert_eq!(items[1].since, Some(NOW - HOUR));
    }

    #[test]
    fn items_carry_fixed_fields_only() {
        let items = connection_items(&accounts("connected", Some(NOW + HOUR)), NOW, true);
        let text = serde_json::to_string(&items).unwrap();
        assert_eq!(
            text,
            format!(
                r#"[{{"area":"connections","source":"claude-sign-in","level":"red","until":{}}}]"#,
                NOW + HOUR
            )
        );
    }
}
