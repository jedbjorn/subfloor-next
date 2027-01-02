//! Who runs a research turn. Automatic tries the default order, DeepSeek
//! Flash → Sol → Sonnet, and takes the first lead available at dispatch.
//! A pick follows a Codex family or a Claude Code alias, or names an exact
//! model. OpenCode uses model IDs from the login’s DeepSeek and Ollama Cloud
//! keys. A pick is used alone and never replaced.
//!
//! Everyone researches on their own accounts: their Codex, their Claude Code
//! and the keys they added to the vault, never the owner's. Native Claude
//! and OpenCode research also need the research sandbox on this host.
use crate::{Api, App, auth::Operator, bad, connections, models};
use axum::{
    Json,
    body::Bytes,
    extract::{Extension, State},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json as DbJson;

/// No lead can run research for this login now.
pub(crate) const NO_LEAD: &str =
    "Research needs Codex, Claude Code or an OpenCode key. Ask DevOps.";
const OPENCODE_OFF: &str = "OpenCode is not enabled on this server.";
const OPENCODE_MISSING: &str = crate::runner::opencode::MISSING;
const OPENCODE_UNTRUSTED: &str = crate::runner::opencode::UNTRUSTED;
const NO_OPENCODE_SANDBOX: &str = "This server cannot sandbox OpenCode for web research.";
const NO_AI_KEY: &str = "Add a DeepSeek or Ollama Cloud key in the Vault.";
const AI_KEY_CLOSED: &str = "The vault is closed until the server owner opens it.";
const AI_KEY_REJECTED: &str = "The provider rejected the DeepSeek or Ollama Cloud key.";
const NO_FLASH: &str = "No DeepSeek Flash model is listed on that key.";
const CODEX_OFF: &str = "Sign in to Codex under Connections.";
const NO_LUNA: &str = "Codex lists no Luna model.";
const NO_SOL: &str = "Codex lists no Sol model with that effort.";
const CLAUDE_OFF: &str = "Sign in to Claude Code under Connections.";
const NO_HAIKU: &str = "Claude Code lists no Haiku model.";
const NO_SONNET: &str = "Claude Code lists no Sonnet model.";
const MODEL_GONE: &str = "The chosen model is no longer listed.";
const EFFORT_GONE: &str = "The chosen model does not offer that effort.";
const RESERVED: &str = "Usage is at the reserve.";
const NO_SANDBOX: &str = super::sandbox::UNAVAILABLE;
const FIELDS: &str = "Choose a research lead with a listed model and thinking level.";
const OPEN_MODEL: &str = "Choose a listed OpenCode model.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Pick {
    Flash,
    Sol,
    Sonnet,
    Luna,
    Haiku,
    OpenCode,
}

impl Pick {
    /// The Automatic order.
    pub(crate) const ORDER: [Pick; 3] = [Pick::Flash, Pick::Sol, Pick::Sonnet];

    const ALL: [Pick; 6] = [
        Pick::Flash,
        Pick::Sol,
        Pick::Sonnet,
        Pick::Luna,
        Pick::Haiku,
        Pick::OpenCode,
    ];

    pub(crate) fn provider(self) -> &'static str {
        match self {
            Pick::Flash | Pick::OpenCode => "opencode",
            Pick::Sol | Pick::Luna => "codex",
            Pick::Sonnet | Pick::Haiku => "claude",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Pick::Flash => "DeepSeek Flash",
            Pick::Sol => "Sol",
            Pick::Sonnet => "Sonnet",
            Pick::Luna => "Luna",
            Pick::Haiku => "Haiku",
            Pick::OpenCode => "OpenCode",
        }
    }
}

/// A resolved lead, as a run records it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Lead {
    pub id: Pick,
    pub provider: String,
    /// What was asked for: the family (`sol`), the alias (`sonnet`),
    /// `deepseek-flash` for the matcher, or an exact model.
    pub requested: String,
    /// The model the run is started with.
    pub model: Option<String>,
    /// For an alias, the concrete model the harness reported.
    pub resolved: Option<String>,
    pub effort: Option<String>,
}

impl Lead {
    /// What a turn of any kind is started with.
    pub(crate) fn run(&self) -> models::Lead {
        models::Lead {
            provider: self.provider.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
        }
    }
}

/// A login's own pick. Without `model` the lead follows the latest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choice {
    pub lead: Pick,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// One listed model: its id, effort levels and, for an alias, the model
/// it stands for.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Row {
    pub id: String,
    pub efforts: Vec<String>,
    pub resolved: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Harness {
    pub connected: bool,
    pub models: Vec<Row>,
}

/// A global research key and its model IDs, from vault metadata.
#[derive(Clone, Debug)]
pub(crate) struct Key {
    pub ids: Vec<String>,
    pub sealed: bool,
    pub rejected: bool,
}

impl Key {
    fn reason(&self) -> Option<&'static str> {
        if !self.sealed {
            Some(NO_AI_KEY)
        } else if self.rejected {
            Some(AI_KEY_REJECTED)
        } else {
            None
        }
    }
}

/// Where this server's OpenCode stands, as `runner::opencode::locate`
/// finds it now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OpenCode {
    #[default]
    Off,
    Missing,
    Untrusted,
    Found,
}

/// What the host knows about each harness for one login.
#[derive(Clone, Debug, Default)]
pub(crate) struct Facts {
    /// The web setting is Native: sandboxed harnesses need the sandbox.
    pub native: bool,
    /// The research sandbox works on this host.
    pub sandbox: bool,
    pub opencode: OpenCode,
    pub keys: Vec<Key>,
    pub levels: crate::runner::opencode::Levels,
    /// The vault with that key waits for its password.
    pub closed: bool,
    pub codex: Harness,
    pub claude: Harness,
}

/// Rank of a DeepSeek Flash id, newest highest: DeepSeek's own moving
/// `deepseek-flash` above every numbered `deepseek-v<N>[.<M>]-flash`, which
/// may carry a `-<build>` and a `:<tag>` (Ollama Cloud's `:cloud`,
/// `:1214-cloud`). Anything else, `-lite` and other variants included, is
/// not a flash id.
pub(crate) fn flash_rank(id: &str) -> Option<(u32, u32)> {
    let rest = id.strip_prefix("deepseek-")?;
    let rest = match rest.split_once(':') {
        Some((head, tag)) => {
            let ok = tag
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && tag.len() <= 32
                && tag
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-.".contains(&b));
            if !ok {
                return None;
            }
            head
        }
        None => rest,
    };
    let rest = match rest.rsplit_once('-') {
        Some((head, build))
            if head.ends_with("flash")
                && (2..=8).contains(&build.len())
                && build.bytes().all(|b| b.is_ascii_digit()) =>
        {
            head
        }
        _ => rest,
    };
    let version = rest.strip_suffix("flash")?;
    if version.is_empty() {
        return Some((u32::MAX, u32::MAX));
    }
    let number = version.strip_prefix('v')?.strip_suffix('-')?;
    let (major, minor) = number.split_once('.').unwrap_or((number, "0"));
    let part = |s: &str| {
        let ok = (1..=4).contains(&s.len())
            && s.bytes().all(|b| b.is_ascii_digit())
            && (s == "0" || !s.starts_with('0'));
        ok.then(|| s.parse::<u32>().ok()).flatten()
    };
    let major = part(major).filter(|m| *m > 0)?;
    Some((major, part(minor)?))
}

/// The newest flash id among full OpenCode ids (`<provider>/<model>`).
pub(crate) fn newest_flash(ids: &[String]) -> Option<&str> {
    ids.iter()
        .filter_map(|id| {
            let (_, model) = id.split_once('/')?;
            Some((flash_rank(model)?, id.as_str()))
        })
        .max_by(|(a, x), (b, y)| {
            a.cmp(b)
                .then_with(|| y.len().cmp(&x.len()))
                .then_with(|| y.cmp(x))
        })
        .map(|(_, id)| id)
}

fn listed<'a>(models: &'a [Row], id: &str) -> Option<&'a Row> {
    models.iter().find(|r| r.id == id)
}

fn missing_key(keys: &[Key]) -> &'static str {
    if keys.iter().any(|k| k.reason() == Some(AI_KEY_REJECTED)) {
        AI_KEY_REJECTED
    } else {
        NO_AI_KEY
    }
}

/// The lead `pick` would run with, or the fixed reason it cannot. Usage
/// readings are checked separately.
pub(crate) fn resolve(
    pick: Pick,
    facts: &Facts,
    choice: Option<&Choice>,
) -> Result<Lead, &'static str> {
    let choice = choice.filter(|c| c.lead == pick);
    let model = choice.and_then(|c| c.model.clone());
    let effort = choice.and_then(|c| c.effort.clone());
    let lead = |requested: &str, model: Option<String>, resolved, effort| Lead {
        id: pick,
        provider: pick.provider().to_owned(),
        requested: requested.to_owned(),
        model,
        resolved,
        effort,
    };
    match pick {
        Pick::Flash | Pick::OpenCode => {
            match facts.opencode {
                OpenCode::Found => {}
                OpenCode::Off => return Err(OPENCODE_OFF),
                OpenCode::Missing => return Err(OPENCODE_MISSING),
                OpenCode::Untrusted => return Err(OPENCODE_UNTRUSTED),
            }
            let mut usable = facts
                .keys
                .iter()
                .filter(|k| k.reason().is_none())
                .peekable();
            let (id, requested) = if let Some(id) = model.as_deref() {
                let key = facts.keys.iter().find(|k| k.ids.iter().any(|m| m == id));
                let key = key.ok_or_else(|| {
                    if usable.peek().is_some() {
                        MODEL_GONE
                    } else {
                        missing_key(&facts.keys)
                    }
                })?;
                if let Some(reason) = key.reason() {
                    return Err(reason);
                }
                (id, id)
            } else if pick == Pick::Flash {
                if usable.peek().is_none() {
                    return Err(missing_key(&facts.keys));
                }
                // Prefer DeepSeek's Flash over Ollama Cloud's, as Automatic always has.
                let id = usable.find_map(|k| newest_flash(&k.ids)).ok_or(NO_FLASH)?;
                (id, "deepseek-flash")
            } else {
                return Err(OPEN_MODEL);
            };
            if effort.as_ref().is_some_and(|e| {
                facts
                    .levels
                    .get(id)
                    .is_some_and(|levels| !levels.contains(e))
            }) {
                return Err(EFFORT_GONE);
            }
            if facts.native && !facts.sandbox {
                return Err(NO_OPENCODE_SANDBOX);
            }
            if facts.closed {
                return Err(AI_KEY_CLOSED);
            }
            Ok(lead(requested, Some(id.to_owned()), None, effort))
        }
        Pick::Sol | Pick::Luna => {
            if !facts.codex.connected {
                return Err(CODEX_OFF);
            }
            let family = if pick == Pick::Sol { "sol" } else { "luna" };
            let wanted = match model.as_deref() {
                Some(id) => id.to_owned(),
                None if pick == Pick::Sol => {
                    let rows: Vec<Value> = facts
                        .codex
                        .models
                        .iter()
                        .map(|r| json!({"id": r.id, "efforts": r.efforts}))
                        .collect();
                    models::newest_release(&rows, family, effort.as_deref().unwrap_or("medium"))
                        .ok_or(NO_SOL)?
                }
                None => facts
                    .codex
                    .models
                    .iter()
                    .filter_map(|r| Some((models::release_version(&r.id, family)?, &r.id)))
                    .max_by_key(|(version, _)| *version)
                    .map(|(_, id)| id.clone())
                    .ok_or(NO_LUNA)?,
            };
            let row = listed(&facts.codex.models, &wanted).ok_or(MODEL_GONE)?;
            if effort.as_ref().is_some_and(|e| !row.efforts.contains(e)) {
                return Err(EFFORT_GONE);
            }
            let effort = effort.or_else(|| row.efforts.iter().find(|e| *e == "medium").cloned());
            Ok(lead(
                model.as_deref().unwrap_or(family),
                Some(wanted),
                None,
                effort,
            ))
        }
        Pick::Sonnet | Pick::Haiku => {
            if !facts.claude.connected {
                return Err(CLAUDE_OFF);
            }
            let alias = if pick == Pick::Sonnet {
                "sonnet"
            } else {
                "haiku"
            };
            let wanted = model.clone().unwrap_or_else(|| alias.to_owned());
            let Some(row) = listed(&facts.claude.models, &wanted) else {
                return Err(if model.is_some() {
                    MODEL_GONE
                } else if pick == Pick::Sonnet {
                    NO_SONNET
                } else {
                    NO_HAIKU
                });
            };
            if effort.as_ref().is_some_and(|e| !row.efforts.contains(e)) {
                return Err(EFFORT_GONE);
            }
            if facts.native && !facts.sandbox {
                return Err(NO_SANDBOX);
            }
            Ok(lead(
                &wanted,
                Some(wanted.clone()),
                row.resolved.clone(),
                effort,
            ))
        }
    }
}

/// One default as the leads route shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Status {
    pub pick: Pick,
    pub lead: Option<Lead>,
    /// Why it cannot run now; None when it can.
    pub reason: Option<&'static str>,
}

/// The requested picks with runnability applied.
fn statuses(facts: &Facts, choice: Option<&Choice>, picks: &[Pick]) -> Vec<Status> {
    picks
        .iter()
        .copied()
        .map(|pick| {
            let resolved = resolve(pick, facts, choice);
            Status {
                pick,
                reason: resolved.as_ref().err().copied(),
                lead: resolved.ok(),
            }
        })
        .collect()
}

/// The lead a run uses now: the login's pick alone, else the first
/// available default. Err is the fixed reason.
pub(crate) fn select(statuses: &[Status], choice: Option<&Choice>) -> Result<Lead, &'static str> {
    if let Some(choice) = choice {
        let status = statuses.iter().find(|s| s.pick == choice.lead);
        return match status {
            Some(Status {
                lead: Some(lead),
                reason: None,
                ..
            }) => Ok(lead.clone()),
            Some(Status {
                reason: Some(r), ..
            }) => Err(r),
            _ => Err(NO_LEAD),
        };
    }
    statuses
        .iter()
        .find(|s| s.reason.is_none())
        .and_then(|s| s.lead.clone())
        .ok_or(NO_LEAD)
}

fn rows(listing: &models::Listing) -> Vec<Row> {
    if !listing.usable() {
        return Vec::new();
    }
    listing
        .models()
        .iter()
        .map(|m| Row {
            id: m.id().to_owned(),
            efforts: m.efforts().map(<[String]>::to_vec).unwrap_or_default(),
            resolved: m.resolved().map(String::from),
        })
        .collect()
}

async fn keys(app: &App, login: &str) -> sqlx::Result<Vec<Key>> {
    let entries = sqlx::query_as::<_, (String, Vec<String>, bool, bool)>(
        "SELECT kind, models, sealed IS NOT NULL, coalesce(check_status = 'rejected', false)
         FROM vault_entries WHERE project_id IS NULL AND alias IS NULL
           AND kind IN ('deepseek','ollama-cloud') AND owner_login=$1 ORDER BY kind",
    )
    .bind(login)
    .fetch_all(&app.db)
    .await?;
    Ok(entries
        .into_iter()
        .map(|(kind, names, sealed, rejected)| Key {
            ids: names
                .into_iter()
                .map(|name| format!("{kind}/{name}"))
                .collect(),
            sealed,
            rejected,
        })
        .collect())
}

async fn harness(app: &App, login: &str, provider: &'static str) -> Harness {
    let Ok(home) = connections::profile(app, login).await else {
        return Harness::default();
    };
    let (status, listing) = tokio::join!(
        connections::provider_status(app, provider, home.as_deref()),
        models::available(app, login, provider)
    );
    Harness {
        connected: status == "connected",
        models: rows(&listing),
    }
}

/// Gather what `picks` need, from `login`'s own accounts and keys.
async fn facts(app: &App, login: &str, picks: &[Pick], read_levels: bool) -> sqlx::Result<Facts> {
    let wants = |provider| picks.iter().any(|p| p.provider() == provider);
    // Found on every read: an OpenCode installed after startup counts.
    let opencode = match crate::runner::opencode::locate(&app.cfg) {
        crate::runner::opencode::Executable::Found(_) => OpenCode::Found,
        crate::runner::opencode::Executable::Off => OpenCode::Off,
        crate::runner::opencode::Executable::Missing => OpenCode::Missing,
        crate::runner::opencode::Executable::Untrusted => OpenCode::Untrusted,
    };
    let keys = async {
        if wants("opencode") {
            keys(app, login).await
        } else {
            Ok(Vec::new())
        }
    };
    let levels = async {
        if read_levels && wants("opencode") && opencode == OpenCode::Found {
            crate::runner::opencode::levels(&app.cfg, login).await
        } else {
            Default::default()
        }
    };
    let codex = async {
        if wants("codex") {
            harness(app, login, "codex").await
        } else {
            Harness::default()
        }
    };
    let claude = async {
        if wants("claude") {
            harness(app, login, "claude").await
        } else {
            Harness::default()
        }
    };
    let native = super::settings::current(&app.db).await? == super::settings::Backend::Native;
    let sandbox = async {
        native && (wants("claude") || wants("opencode")) && super::sandbox::available().await
    };
    let (keys, levels, codex, claude, sandbox) = tokio::join!(keys, levels, codex, claude, sandbox);
    Ok(Facts {
        native,
        sandbox,
        opencode,
        keys: keys?,
        levels,
        closed: crate::vault::closed().await,
        codex,
        claude,
    })
}

/// Apply stored usage to a resolved status.
async fn capacity(app: &App, login: &str, status: &mut Status) -> sqlx::Result<()> {
    if let Some(lead) = &status.lead
        && matches!(lead.provider.as_str(), "codex" | "claude")
    {
        let mut probe = lead.run();
        if let Some(resolved) = &lead.resolved {
            probe.model = Some(resolved.clone());
        }
        if models::reserve::reserved(app, login, &probe).await? {
            status.reason = Some(RESERVED);
        }
    }
    Ok(())
}

pub(crate) async fn choice(app: &App, login: &str) -> sqlx::Result<Option<Choice>> {
    let raw: Option<Value> =
        sqlx::query_scalar("SELECT research_choice FROM operators WHERE login=$1")
            .bind(login)
            .fetch_optional(&app.db)
            .await?
            .flatten();
    // A stored pick this build no longer understands counts as Automatic.
    Ok(raw.and_then(|v| serde_json::from_value(v).ok()))
}

/// What to look at: the login's pick alone, else every default.
fn picks(choice: Option<&Choice>) -> Vec<Pick> {
    choice.map_or(Pick::ORDER.to_vec(), |c| vec![c.lead])
}

/// Whether dispatch needs the OpenCode effort reading.
fn checks_effort(choice: Option<&Choice>) -> bool {
    choice.is_some_and(|c| c.lead.provider() == "opencode" && c.effort.is_some())
}

/// The login's selected lead or the defaults in Automatic order.
pub(crate) async fn current(
    app: &App,
    login: &str,
    choice: Option<&Choice>,
) -> sqlx::Result<Vec<Status>> {
    let picks = picks(choice);
    let facts = facts(app, login, &picks, checks_effort(choice)).await?;
    known(app, login, statuses(&facts, choice, &picks)).await
}

async fn known(app: &App, login: &str, mut statuses: Vec<Status>) -> sqlx::Result<Vec<Status>> {
    for s in &mut statuses {
        capacity(app, login, s).await?;
    }
    Ok(statuses)
}

/// The models a login may pin for `pick`, with the harness's effort levels.
fn model_rows(facts: &Facts, pick: Pick) -> Vec<Row> {
    match pick {
        Pick::Flash | Pick::OpenCode => facts
            .keys
            .iter()
            .flat_map(|key| &key.ids)
            .filter(|id| {
                pick == Pick::OpenCode
                    || id
                        .split_once('/')
                        .is_some_and(|(_, m)| flash_rank(m).is_some())
            })
            .map(|id| Row {
                id: id.clone(),
                efforts: facts.levels.get(id).cloned().unwrap_or_default(),
                resolved: None,
            })
            .collect(),
        Pick::Sol | Pick::Luna => facts
            .codex
            .models
            .iter()
            .filter(|r| {
                models::release_family(&r.id)
                    == Some(if pick == Pick::Sol { "sol" } else { "luna" })
            })
            .cloned()
            .collect(),
        Pick::Sonnet | Pick::Haiku => facts
            .claude
            .models
            .iter()
            .filter(|r| {
                r.id.contains(if pick == Pick::Sonnet {
                    "sonnet"
                } else {
                    "haiku"
                })
            })
            .cloned()
            .collect(),
    }
}

fn model_efforts(facts: &Facts, pick: Pick, id: &str) -> Vec<String> {
    let rows = match pick.provider() {
        "codex" => &facts.codex.models,
        "claude" => &facts.claude.models,
        _ => return facts.levels.get(id).cloned().unwrap_or_default(),
    };
    listed(rows, id)
        .map(|row| row.efforts.clone())
        .unwrap_or_default()
}

fn formed_route(choice: Option<&Choice>) -> (Option<&Choice>, Vec<Pick>) {
    let choice = choice.filter(|c| c.lead.provider() != "opencode");
    (
        choice,
        choice.map_or(vec![Pick::Sol, Pick::Sonnet], |c| vec![c.lead]),
    )
}

/// The lead for a text of a fixed form: OpenCode cannot hold a model to a schema.
pub(crate) async fn formed(app: &App, login: &str) -> sqlx::Result<Result<Lead, &'static str>> {
    let saved = choice(app, login).await?;
    let (choice, picks) = formed_route(saved.as_ref());
    let facts = facts(app, login, &picks, false).await?;
    let statuses = known(app, login, statuses(&facts, choice, &picks)).await?;
    Ok(select(&statuses, choice))
}

/// The lead a research run for `login` uses now.
pub(crate) async fn dispatch(app: &App, login: &str) -> sqlx::Result<Result<Lead, &'static str>> {
    let choice = choice(app, login).await?;
    let statuses = current(app, login, choice.as_ref()).await?;
    Ok(select(&statuses, choice.as_ref()))
}

/// Whether only the closed vault keeps a research run for `login` from a
/// lead: it waits then. Automatic goes on with the next one that can.
pub(super) async fn waits(app: &App, login: &str, own: Option<&Choice>) -> sqlx::Result<bool> {
    let saved = match own {
        Some(_) => None,
        None => choice(app, login).await?,
    };
    let choice = own.or(saved.as_ref());
    let statuses = current(app, login, choice).await?;
    Ok(select(&statuses, choice).is_err()
        && statuses.iter().any(|s| s.reason == Some(AI_KEY_CLOSED)))
}

/// The same route for a planner's question about the code. Its subagent runs
/// in the checkout, so it does not need the sandbox web research runs in.
pub(crate) async fn reader(app: &App, login: &str) -> sqlx::Result<Result<Lead, &'static str>> {
    let choice = choice(app, login).await?;
    let picks = picks(choice.as_ref());
    let mut facts = facts(app, login, &picks, checks_effort(choice.as_ref())).await?;
    facts.native = false;
    let statuses = known(app, login, statuses(&facts, choice.as_ref(), &picks)).await?;
    Ok(select(&statuses, choice.as_ref()))
}

async fn view(
    app: &App,
    login: &str,
    facts: &Facts,
    choice: Option<&Choice>,
) -> sqlx::Result<Value> {
    let defaults = known(app, login, statuses(facts, None, &Pick::ALL)).await?;
    let automatic = select(&defaults[..Pick::ORDER.len()], None);
    let mut chosen = if let Some(choice) = choice {
        known(app, login, statuses(facts, Some(choice), &[choice.lead])).await?
    } else {
        Vec::new()
    };
    let picked = if choice.is_some() {
        select(&chosen, choice)
    } else {
        automatic.clone()
    };
    let chosen = chosen.pop();
    let mut leads = Vec::new();
    for default in defaults {
        let pick = default.pick;
        let status = chosen
            .as_ref()
            .filter(|s| s.pick == pick)
            .unwrap_or(&default);
        let lead = status.lead.as_ref();
        let reason = status.reason;
        let mut listed = Vec::new();
        for row in model_rows(facts, pick) {
            let exact = Choice {
                lead: pick,
                model: Some(row.id.clone()),
                effort: None,
            };
            let mut status = statuses(facts, Some(&exact), &[pick]).remove(0);
            capacity(app, login, &mut status).await?;
            let mut model = json!({"id": row.id, "efforts": row.efforts});
            if let Some(reason) = status.reason {
                model["reason"] = json!(reason);
            }
            listed.push(model);
        }
        leads.push(json!({
            "id": pick, "label": pick.label(), "provider": pick.provider(),
            "available": reason.is_none(), "reason": reason,
            "requested": lead.map(|l| &l.requested),
            "model": lead.and_then(|l| l.model.as_ref()),
            "resolved": lead.and_then(|l| l.resolved.as_ref()),
            "effort": lead.and_then(|l| l.effort.as_ref()),
            "default_reason": default.reason,
            "efforts": lead.and_then(|l| l.model.as_deref())
                .map(|id| model_efforts(facts, pick, id)).unwrap_or_default(),
            "default_efforts": default.lead.as_ref().and_then(|l| l.model.as_deref())
                .map(|id| model_efforts(facts, pick, id)).unwrap_or_default(),
            "models": listed,
        }));
    }
    let mut out = json!({
        "choice": choice, "selected": picked.as_ref().ok().map(|l| l.id),
        "automatic": automatic.ok().map(|l| l.id), "leads": leads,
    });
    if let Err(message) = picked {
        out["message"] = json!(message);
    }
    Ok(out)
}

pub(crate) async fn read(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
) -> Api {
    let choice = choice(&app, &login).await?;
    let facts = facts(&app, &login, &Pick::ALL, true).await?;
    Ok(Json(view(&app, &login, &facts, choice.as_ref()).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Put {
    choice: Option<Choice>,
}

/// `PUT /api/research/leads {choice}`: the caller's own pick, checked
/// against the live lists; `null` is Automatic.
pub(crate) async fn write(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    body: Bytes,
) -> Api {
    let put: Put = serde_json::from_slice(&body).map_err(|_| bad(FIELDS))?;
    if let Some(c) = &put.choice {
        let syntax = |s: &Option<String>, max| {
            s.as_ref().is_none_or(|v| {
                !v.is_empty()
                    && v.len() <= max
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.:/~".contains(&b))
            })
        };
        if !syntax(&c.model, 128) || !syntax(&c.effort, 24) {
            return Err(bad(FIELDS));
        }
    }
    let facts = facts(&app, &login, &Pick::ALL, true).await?;
    if let Some(c) = &put.choice {
        resolve(c.lead, &facts, Some(c)).map_err(bad)?;
    }
    let response = view(&app, &login, &facts, put.choice.as_ref()).await?;
    sqlx::query("UPDATE operators SET research_choice=$2 WHERE login=$1")
        .bind(&login)
        .bind(put.choice.as_ref().map(DbJson))
        .execute(&app.db)
        .await?;
    app.private_changed_in(
        &login,
        crate::changes::What::about(crate::changes::About::Research),
    );
    Ok(Json(response))
}

/// Every fixed sentence this module can show, for the message tests.
#[cfg(test)]
pub(crate) const MESSAGES: &[&str] = &[
    NO_LEAD,
    OPENCODE_OFF,
    OPENCODE_MISSING,
    OPENCODE_UNTRUSTED,
    NO_OPENCODE_SANDBOX,
    NO_AI_KEY,
    AI_KEY_REJECTED,
    NO_FLASH,
    CODEX_OFF,
    NO_SOL,
    NO_LUNA,
    CLAUDE_OFF,
    NO_SONNET,
    NO_HAIKU,
    OPEN_MODEL,
    MODEL_GONE,
    EFFORT_GONE,
    RESERVED,
    NO_SANDBOX,
    FIELDS,
];

#[cfg(test)]
mod tests;
