//! Managed components: third-party programs the host installs and keeps
//! current on machines, as part of an add-on. The server downloads a pinned
//! version once, keeps it only when its checksums agree, and sends the bytes
//! to the machine over the existing runner connection; the machine checks
//! them again before installing. Machines need no internet access and get no
//! credentials. Every message an operator sees is fixed text.
pub(crate) mod browser;
pub(crate) mod catalog;
pub(crate) mod fetch;
pub(crate) mod project_browsers;
mod upkeep;

pub(crate) use upkeep::{browsers_for_box, ensure, prepare, seed};

use crate::{
    Api, ApiError, App,
    auth::{LOCAL, Operator},
    bad,
    changes::{About, What},
    conflict, denied,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    http::StatusCode,
    routing::{get, post},
};
use catalog::{Component, Version};
use fetch::Problem;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/components", get(list))
        .route("/api/components/{id}/adopt", post(adopt))
}

// ---------- Fixed messages ----------

pub const CHECKSUM: &str = "The download did not match its checksum. Nothing was installed.";
pub const INVALID: &str = "The release could not be verified. Nothing was installed.";
pub const UNREACHABLE: &str =
    "Add-on downloads could not be reached. The installed version keeps working.";
pub const SIGNER: &str = "The installer is not signed by the expected publisher.";
pub const POSTPONED: &str = "The update was postponed because the desktop was in use.";
pub const FAILED: &str = "The installer did not finish. Check again later.";
pub const NO_ANSWER: &str = "The machine did not answer during the install. Check again.";
pub const ELEVATED: &str = "Desktop control is elevated. Reinstall it from an unelevated session.";
pub const SIGN_IN: &str = "Sign the dev account in to the Windows desktop.";
pub const LOCKED: &str = "The Windows desktop is locked. Unlock it to continue.";
pub const INSTALLING: &str = "Desktop control is being installed. Check again in a minute.";
pub const PENDING: &str = "Check this machine to install the pinned version.";

pub fn problem_message(p: Problem) -> &'static str {
    match p {
        Problem::Unreachable => UNREACHABLE,
        Problem::Checksum => CHECKSUM,
        Problem::Invalid => INVALID,
    }
}

fn problem_code_message(code: &str) -> &'static str {
    match code {
        "checksum" => CHECKSUM,
        "invalid" => INVALID,
        _ => UNREACHABLE,
    }
}

/// The fixed message for an install outcome other than a clean install.
pub fn outcome_message(outcome: &str) -> &'static str {
    match outcome {
        "busy" => POSTPONED,
        "checksum" => CHECKSUM,
        "signer" => SIGNER,
        "elevated" => ELEVATED,
        "no_answer" => NO_ANSWER,
        _ => FAILED,
    }
}

// ---------- What a runner may report ----------

const DESKTOP: [&str; 5] = ["ready", "signed_out", "locked", "stopped", "missing"];

/// A runner's `components` map, reduced to known ids, versions and words.
/// Anything else a runner sends is dropped.
pub fn observed(platform: &str, reported: &Value) -> Value {
    let mut out = serde_json::Map::new();
    for c in catalog::for_platform(platform) {
        let entry = &reported[&c.id];
        if !entry.is_object() {
            continue;
        }
        let version = entry["version"]
            .as_str()
            .and_then(Version::parse)
            .map(|v| v.to_string());
        if !c.desktop() {
            out.insert(c.id.clone(), json!({"version": version}));
            continue;
        }
        let desktop = entry["desktop"]
            .as_str()
            .filter(|d| DESKTOP.contains(d))
            .unwrap_or("missing");
        out.insert(
            c.id.clone(),
            json!({"version": version, "desktop": if version.is_some() { desktop } else { "missing" },
                   "elevated": entry["elevated"] == true && version.is_some()}),
        );
    }
    Value::Object(out)
}

// ---------- Machine lines ----------

#[derive(sqlx::FromRow)]
struct State_ {
    component: String,
    platform: String,
    version: String,
    sha256: String,
    source: String,
    revision: i64,
    newer: Option<String>,
    problem: Option<String>,
}

async fn states(app: &App) -> sqlx::Result<Vec<State_>> {
    sqlx::query_as(
        "SELECT p.component,p.platform,p.version,p.sha256,p.source,p.revision,l.newer,l.problem
         FROM component_pins p LEFT JOIN component_listings l USING (component,platform)
         WHERE p.state='current'",
    )
    .fetch_all(&app.db)
    .await
}

/// The newest install attempt per machine and component.
async fn attempts(app: &App) -> sqlx::Result<Vec<(Uuid, String, String, String)>> {
    sqlx::query_as(
        "SELECT DISTINCT ON (machine_id,component) machine_id,component,version,outcome
         FROM component_installs ORDER BY machine_id,component,id DESC",
    )
    .fetch_all(&app.db)
    .await
}

/// One line per component on a machine: what is installed, the pin, and a
/// fixed label and message. The owner also sees a newer release to Use.
fn line(
    c: &Component,
    observation: &Value,
    state: Option<&State_>,
    attempt: Option<(&str, &str)>,
    installing: bool,
    owner: bool,
) -> Value {
    let seen = &observation["components"][&c.id];
    let installed = seen["version"].as_str();
    let pinned = state.map(|s| s.version.as_str());
    let placeholder = state.is_some_and(|s| browser::unavailable(c, &s.sha256));
    let (label, level, message) = if placeholder {
        ("Not available", "warn", browser::NOT_IN_BUILD)
    } else if !c.desktop() && observation["runner"] == true && !browser::supported(observation) {
        ("Not available", "warn", browser::RUNNER)
    } else if installing {
        if c.desktop() {
            ("Installing", "accent", INSTALLING)
        } else {
            ("Preparing", "accent", browser::PREPARING)
        }
    } else if installed.is_some() && installed == pinned && !c.desktop() {
        ("Ready", "good", "")
    } else if installed.is_some() && installed == pinned {
        if seen["elevated"] == true {
            ("Administrator", "warn", ELEVATED)
        } else {
            match seen["desktop"].as_str() {
                Some("ready") => ("Ready", "good", ""),
                Some("locked") => ("Locked", "warn", LOCKED),
                Some("signed_out") => ("Signed out", "warn", SIGN_IN),
                _ => ("Not running", "warn", SIGN_IN),
            }
        }
    } else {
        let label = if installed.is_some() {
            "Update waiting"
        } else {
            "Not installed"
        };
        let refused = attempt
            .filter(|(version, outcome)| Some(*version) == pinned && *outcome != "installed");
        let message = if let Some((_, outcome)) = refused {
            outcome_message(outcome)
        } else if let Some(problem) = state.and_then(|s| s.problem.as_deref()) {
            problem_code_message(problem)
        } else {
            PENDING
        };
        (label, "warn", message)
    };
    let mut line = json!({"id": c.id, "name": c.name, "program": c.program(), "platform": c.platform,
        "pack": c.pack, "installed": installed,
        "pinned": pinned, "label": label, "level": level, "message": message});
    if owner && let Some(s) = state {
        line["revision"] = json!(s.revision);
        line["newer"] = json!(s.newer);
        // Playwright publishes no checksums: an adopted version was hashed
        // on its first download, and the owner sees that once.
        if !c.desktop() && s.source == "adopted" {
            line["note"] = json!(browser::FIRST_USE);
        }
        // A refused or unreachable download the machine line does not already say.
        if let Some(problem) = s.problem.as_deref().map(problem_code_message)
            && problem != message
        {
            line["download"] = json!(problem);
        }
    }
    line
}

/// Add `components` lines to every machine whose platform has components.
pub async fn annotate(app: &App, machines: &mut Value, owner: bool) -> sqlx::Result<()> {
    let states = states(app).await?;
    let attempts = attempts(app).await?;
    // Desktop control is on every Windows machine; other components only
    // where a project enabled their add-on.
    let used = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT DISTINCT machine_id,unnest(packs) FROM dev_environments",
    )
    .fetch_all(&app.db)
    .await?;
    for machine in machines.as_array_mut().into_iter().flatten() {
        let platform = machine["platform"].as_str().unwrap_or_default().to_owned();
        let id = machine["id"].as_str().and_then(|s| Uuid::parse_str(s).ok());
        let observation = machine["observation"].clone();
        let lines: Vec<_> = catalog::for_platform(&platform)
            .filter(|c| {
                c.desktop()
                    || used
                        .iter()
                        .any(|(m, pack)| Some(*m) == id && *pack == c.pack)
            })
            .map(|c| {
                let state = states
                    .iter()
                    .find(|s| s.component == c.id && s.platform == platform);
                let attempt = attempts
                    .iter()
                    .find(|a| Some(a.0) == id && a.1 == c.id)
                    .map(|a| (a.2.as_str(), a.3.as_str()));
                let installing = id.is_some_and(upkeep::installing);
                line(c, &observation, state, attempt, installing, owner)
            })
            .collect();
        if !lines.is_empty() {
            machine["components"] = json!(lines);
        }
    }
    Ok(())
}

// ---------- Attention ----------

/// Owner items, at most one per source: a release waiting for Use, a
/// download problem, a machine whose install was refused or failed.
pub async fn attention(app: &App) -> sqlx::Result<Vec<&'static str>> {
    // Desktop control counts on every paired Windows machine; the browsers
    // only on machines where a project uses the Browser add-on.
    let (held, problem, install) = sqlx::query_as::<_, (bool, bool, bool)>(
        "WITH paired AS (SELECT id,platform,observation FROM dev_machines WHERE runner<>'' OR kind='local'),
         uses AS (SELECT w.id,w.platform,w.observation,c.component FROM paired w
                  CROSS JOIN (SELECT DISTINCT component FROM component_pins) c
                  WHERE c.component<>$1 OR EXISTS(SELECT FROM dev_environments e
                        WHERE e.machine_id=w.id AND $2=ANY(e.packs))),
         latest AS (SELECT DISTINCT ON (machine_id,component) machine_id,component,version,outcome
                    FROM component_installs ORDER BY machine_id,component,id DESC)
         SELECT
           EXISTS(SELECT FROM component_listings l JOIN component_pins p USING (component,platform)
                  WHERE p.state='current' AND l.newer IS NOT NULL
                    AND EXISTS(SELECT FROM uses w WHERE w.platform=l.platform AND w.component=l.component)),
           EXISTS(SELECT FROM component_listings l
                  WHERE l.problem IS NOT NULL
                    AND EXISTS(SELECT FROM uses w WHERE w.platform=l.platform AND w.component=l.component)),
           EXISTS(SELECT FROM latest a JOIN uses w ON w.id=a.machine_id AND w.component=a.component
                  JOIN component_pins p ON p.component=a.component AND p.platform=w.platform AND p.state='current'
                  WHERE a.version=p.version AND a.outcome NOT IN ('installed','busy')
                    AND w.observation->'components'->a.component->>'version' IS DISTINCT FROM p.version)",
    )
    .bind(browser::ID)
    .bind(browser::PACK)
    .fetch_one(&app.db)
    .await?;
    let mut items = Vec::new();
    if held {
        items.push("addon-update");
    }
    if problem {
        items.push("addon-download");
    }
    if install {
        items.push("addon-install");
    }
    Ok(items)
}

// ---------- Owner API ----------

async fn list(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let mut out = Vec::new();
    for c in catalog::all() {
        let pin = upkeep::current(&app.db, c).await?;
        let listing = sqlx::query_as::<_, (Option<String>, Option<String>, Option<i64>)>(
            "SELECT newer,problem,extract(epoch FROM checked_at)::bigint FROM component_listings
             WHERE component=$1 AND platform=$2",
        )
        .bind(&c.id)
        .bind(&c.platform)
        .fetch_optional(&app.db)
        .await?
        .unwrap_or_default();
        let cached = fetch::cached(&app.cfg.state, c, pin.version, &pin.sha256, pin.size as u64)
            .await
            .is_some();
        let unavailable = browser::unavailable(c, &pin.sha256);
        out.push(json!({"id": c.id, "name": c.name, "pack": c.pack, "platform": c.platform,
            "message": if unavailable { browser::NOT_IN_BUILD } else { "" },
            "pinned": {"version": pin.version.to_string(), "source": pin.source, "pinned_by": pin.pinned_by,
                       "pinned_at": pin.pinned_at, "revision": pin.revision},
            "newer": listing.0, "problem": listing.1.as_deref().map(problem_code_message),
            "checked_at": listing.2, "cached": cached}));
    }
    Ok(Json(json!({"components": out})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Adopt {
    /// The browsers have a pin per platform.
    platform: String,
    version: String,
    revision: i64,
}

/// The owner's Use: fetch and verify a newer release from the live list,
/// then pin it. Machines get it at their next Check.
async fn adopt(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<String>,
    Json(body): Json<Adopt>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let pinned = pin_listed(
        &app,
        (&id, &body.platform),
        &body.version,
        body.revision,
        &login,
    )
    .await?;
    Ok(Json(json!({"pinned": pinned})))
}

/// Fetch, verify and pin a listed newer release. The owner's Use and
/// DevOps both come here. Returns the pinned version.
pub(crate) async fn pin_listed(
    app: &App,
    (id, platform): (&str, &str),
    version: &str,
    revision: i64,
    by: &str,
) -> Api<String> {
    let c = catalog::find(id, platform).ok_or_else(|| bad("Unknown add-on component."))?;
    let version = Version::parse(version).ok_or_else(|| bad("Choose a listed release."))?;
    match upkeep::adopt(app, c, version, revision, by).await {
        Ok(()) => {
            app.changed_in(What::about(About::Machines));
            Ok(version.to_string())
        }
        Err(upkeep::AdoptError::Stale) => Err(conflict(
            "The pinned version changed. Refresh and try again.",
        )),
        Err(upkeep::AdoptError::NotListed) => Err(bad("Choose a newer listed release.")),
        Err(upkeep::AdoptError::Fetch(p)) => {
            app.changed_in(What::about(About::Machines));
            Err(ApiError(StatusCode::BAD_GATEWAY, problem_message(p).into()))
        }
        Err(upkeep::AdoptError::Db(e)) => Err(e.into()),
    }
}

/// Each add-on component with its pin and any newer listed release, as the
/// owner's Add-ons screen shows them. For DevOps.
pub(crate) async fn pins(app: &App) -> sqlx::Result<Vec<Value>> {
    let mut out = Vec::new();
    for c in catalog::all() {
        let pin = upkeep::current(&app.db, c).await?;
        let (newer, problem) = sqlx::query_as::<_, (Option<String>, Option<String>)>(
            "SELECT newer,problem FROM component_listings WHERE component=$1 AND platform=$2",
        )
        .bind(&c.id)
        .bind(&c.platform)
        .fetch_optional(&app.db)
        .await?
        .unwrap_or_default();
        out.push(json!({"id": c.id, "name": c.name, "platform": c.platform,
            "pinned": pin.version.to_string(), "revision": pin.revision, "newer": newer,
            "problem": problem.as_deref().map(problem_code_message)}));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runners_report_only_known_versions_and_words() {
        let reported = json!({
            "dos-win-mcp": {"version": "0.5.0", "desktop": "ready", "elevated": false, "path": "C:\\private"},
            "other": {"version": "1.0.0"}
        });
        assert_eq!(
            observed("windows", &reported),
            json!({"dos-win-mcp": {"version": "0.5.0", "desktop": "ready", "elevated": false}})
        );
        assert_eq!(observed("linux", &reported), json!({}));
        let odd =
            json!({"dos-win-mcp": {"version": "0.5.0 beta", "desktop": "<b>", "elevated": "yes"}});
        assert_eq!(
            observed("windows", &odd),
            json!({"dos-win-mcp": {"version": null, "desktop": "missing", "elevated": false}})
        );
        let unknown =
            json!({"dos-win-mcp": {"version": "0.5.0", "desktop": "asleep", "elevated": true}});
        assert_eq!(
            observed("windows", &unknown),
            json!({"dos-win-mcp": {"version": "0.5.0", "desktop": "missing", "elevated": true}})
        );
        assert_eq!(observed("windows", &json!(null)), json!({}));
    }

    #[test]
    fn machine_lines_use_fixed_words() {
        let c = catalog::find("dos-win-mcp", "windows").unwrap();
        let state = State_ {
            component: c.id.clone(),
            platform: "windows".into(),
            version: "0.5.1".into(),
            sha256: c.sha256.clone(),
            source: "bundled".into(),
            revision: 2,
            newer: Some("0.6.0".into()),
            problem: None,
        };
        let seen = |v: &str, desktop: &str, elevated: bool| json!({"components": {"dos-win-mcp": {"version": v, "desktop": desktop, "elevated": elevated}}});
        let ready = line(
            c,
            &seen("0.5.1", "ready", false),
            Some(&state),
            None,
            false,
            true,
        );
        assert_eq!(
            (ready["label"].as_str(), ready["level"].as_str()),
            (Some("Ready"), Some("good"))
        );
        assert_eq!(ready["newer"], "0.6.0");
        let member = line(
            c,
            &seen("0.5.1", "ready", false),
            Some(&state),
            None,
            false,
            false,
        );
        assert!(member.get("newer").is_none() && member.get("revision").is_none());
        let admin = line(
            c,
            &seen("0.5.1", "ready", true),
            Some(&state),
            None,
            false,
            true,
        );
        assert_eq!(admin["message"], ELEVATED);
        let old = line(
            c,
            &seen("0.5.0", "ready", false),
            Some(&state),
            Some(("0.5.1", "busy")),
            false,
            true,
        );
        assert_eq!(
            (old["label"].as_str(), old["message"].as_str()),
            (Some("Update waiting"), Some(POSTPONED))
        );
        let refused = line(
            c,
            &json!({}),
            Some(&state),
            Some(("0.5.1", "signer")),
            false,
            true,
        );
        assert_eq!(
            (refused["label"].as_str(), refused["message"].as_str()),
            (Some("Not installed"), Some(SIGNER))
        );
        let earlier = line(
            c,
            &json!({}),
            Some(&state),
            Some(("0.5.0", "signer")),
            false,
            true,
        );
        assert_eq!(earlier["message"], PENDING);
        let unreachable = State_ {
            problem: Some("unreachable".into()),
            ..state
        };
        let offline = line(c, &json!({}), Some(&unreachable), None, false, true);
        assert_eq!(offline["message"], UNREACHABLE);
        assert!(offline.get("download").is_none());
        let current = line(
            c,
            &seen("0.5.1", "ready", false),
            Some(&unreachable),
            None,
            false,
            true,
        );
        assert_eq!(
            (current["label"].as_str(), current["download"].as_str()),
            (Some("Ready"), Some(UNREACHABLE))
        );
        let member = line(
            c,
            &seen("0.5.1", "ready", false),
            Some(&unreachable),
            None,
            false,
            false,
        );
        assert!(member.get("download").is_none());
        let busy = line(c, &json!({}), Some(&unreachable), None, true, true);
        assert_eq!(busy["message"], INSTALLING);
    }
}
