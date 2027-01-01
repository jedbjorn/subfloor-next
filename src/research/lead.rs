//! Who runs a research turn. Automatic tries the default order, DeepSeek
//! Flash → Sol → Sonnet, and takes the first lead available at dispatch.
//! "Latest" is resolved then too: Sol through the Codex family list, Sonnet
//! through the `sonnet` alias (its resolved model recorded), Flash through
//! the flash matcher over the ids on their OpenCode key. A login may
//! pick one lead instead; a pick is used alone and never replaced.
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
const NO_SOL: &str = "Codex lists no Sol model with that effort.";
const CLAUDE_OFF: &str = "Sign in to Claude Code under Connections.";
const NO_SONNET: &str = "Claude Code lists no Sonnet model.";
const MODEL_GONE: &str = "The chosen model is no longer listed.";
const EFFORT_GONE: &str = "The chosen model does not offer that effort.";
const RESERVED: &str = "Usage is at the reserve.";
const NO_SANDBOX: &str = super::sandbox::UNAVAILABLE;
const FIELDS: &str = "Choose flash, sol or sonnet, with an optional listed model and effort.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Pick {
    Flash,
    Sol,
    Sonnet,
}

impl Pick {
    /// The Automatic order.
    pub(crate) const ORDER: [Pick; 3] = [Pick::Flash, Pick::Sol, Pick::Sonnet];

    pub(crate) fn provider(self) -> &'static str {
        match self {
            Pick::Flash => "opencode",
            Pick::Sol => "codex",
            Pick::Sonnet => "claude",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Pick::Flash => "DeepSeek Flash",
            Pick::Sol => "Sol",
            Pick::Sonnet => "Sonnet",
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

/// The person's OpenCode key for the Flash lead, from vault metadata.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum FlashKey {
    #[default]
    Missing,
    Rejected,
    /// Full OpenCode ids (`<provider>/<model>`) listed on the first usable
    /// DeepSeek, else Ollama Cloud, entry.
    Present(Vec<String>),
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
    pub flash: FlashKey,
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
        Pick::Flash => {
            match facts.opencode {
                OpenCode::Found => {}
                OpenCode::Off => return Err(OPENCODE_OFF),
                OpenCode::Missing => return Err(OPENCODE_MISSING),
                OpenCode::Untrusted => return Err(OPENCODE_UNTRUSTED),
            }
            let ids = match &facts.flash {
                FlashKey::Missing => return Err(NO_AI_KEY),
                FlashKey::Rejected => return Err(AI_KEY_REJECTED),
                FlashKey::Present(ids) => ids,
            };
            if effort.is_some() {
                return Err(EFFORT_GONE);
            }
            let found = match model {
                Some(m) if ids.contains(&m) => lead(&m.clone(), Some(m), None, None),
                Some(_) => return Err(MODEL_GONE),
                None => {
                    let id = newest_flash(ids).ok_or(NO_FLASH)?;
                    lead("deepseek-flash", Some(id.to_owned()), None, None)
                }
            };
            if facts.native && !facts.sandbox {
                return Err(NO_OPENCODE_SANDBOX);
            }
            if facts.closed {
                return Err(AI_KEY_CLOSED);
            }
            Ok(found)
        }
        Pick::Sol => {
            if !facts.codex.connected {
                return Err(CODEX_OFF);
            }
            let effort = effort.unwrap_or_else(|| "medium".to_owned());
            match model {
                Some(m) => {
                    let row = listed(&facts.codex.models, &m).ok_or(MODEL_GONE)?;
                    if !row.efforts.contains(&effort) {
                        return Err(EFFORT_GONE);
                    }
                    Ok(lead(&m, Some(m.clone()), None, Some(effort)))
                }
                None => {
                    let rows: Vec<Value> = facts
                        .codex
                        .models
                        .iter()
                        .map(|r| json!({"id": r.id, "efforts": r.efforts}))
                        .collect();
                    let id = models::newest_release(&rows, "sol", &effort).ok_or(NO_SOL)?;
                    Ok(lead("sol", Some(id), None, Some(effort)))
                }
            }
        }
        Pick::Sonnet => {
            if !facts.claude.connected {
                return Err(CLAUDE_OFF);
            }
            let wanted = model.clone().unwrap_or_else(|| "sonnet".to_owned());
            let Some(row) = listed(&facts.claude.models, &wanted) else {
                return Err(if model.is_some() {
                    MODEL_GONE
                } else {
                    NO_SONNET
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

/// Every default in Automatic order, with runnability and usage applied.
/// `reserved` names the picks whose usage is at the reserve.
pub(crate) fn statuses(facts: &Facts, choice: Option<&Choice>, reserved: &[Pick]) -> Vec<Status> {
    Pick::ORDER
        .into_iter()
        .map(|pick| {
            let resolved = resolve(pick, facts, choice);
            let reason = match &resolved {
                Err(reason) => Some(*reason),
                Ok(_) if reserved.contains(&pick) => Some(RESERVED),
                Ok(_) => None,
            };
            Status {
                pick,
                lead: resolved.ok(),
                reason,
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

async fn flash_key(app: &App, login: &str) -> sqlx::Result<FlashKey> {
    let entries = sqlx::query_as::<_, (String, Vec<String>, bool, bool)>(
        "SELECT kind, models, sealed IS NOT NULL, coalesce(check_status = 'rejected', false)
         FROM vault_entries WHERE project_id IS NULL AND alias IS NULL
           AND kind IN ('deepseek','ollama-cloud') AND owner_login=$1",
    )
    .bind(login)
    .fetch_all(&app.db)
    .await?;
    let mut found = FlashKey::Missing;
    for kind in ["deepseek", "ollama-cloud"] {
        let Some((_, names, sealed, rejected)) = entries.iter().find(|e| e.0 == kind) else {
            continue;
        };
        let Some(id) = crate::vault::providers::find(kind)
            .and_then(|p| p.ai.as_ref())
            .map(|ai| ai.opencode_id)
        else {
            continue;
        };
        if !sealed {
            continue;
        }
        if *rejected {
            if found == FlashKey::Missing {
                found = FlashKey::Rejected;
            }
            continue;
        }
        let ids: Vec<String> = names.iter().map(|m| format!("{id}/{m}")).collect();
        if newest_flash(&ids).is_some() {
            return Ok(FlashKey::Present(ids));
        }
        if !matches!(found, FlashKey::Present(_)) {
            found = FlashKey::Present(ids);
        }
    }
    Ok(found)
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
pub(crate) async fn facts(app: &App, login: &str, picks: &[Pick]) -> sqlx::Result<Facts> {
    let wants = |p| picks.contains(&p);
    // Found on every read: an OpenCode installed after startup counts.
    let opencode = match crate::runner::opencode::locate(&app.cfg) {
        crate::runner::opencode::Executable::Found(_) => OpenCode::Found,
        crate::runner::opencode::Executable::Off => OpenCode::Off,
        crate::runner::opencode::Executable::Missing => OpenCode::Missing,
        crate::runner::opencode::Executable::Untrusted => OpenCode::Untrusted,
    };
    let flash = async {
        if wants(Pick::Flash) && opencode == OpenCode::Found {
            flash_key(app, login).await
        } else {
            Ok(FlashKey::Missing)
        }
    };
    let codex = async {
        if wants(Pick::Sol) {
            harness(app, login, "codex").await
        } else {
            Harness::default()
        }
    };
    let claude = async {
        if wants(Pick::Sonnet) {
            harness(app, login, "claude").await
        } else {
            Harness::default()
        }
    };
    let native = super::settings::current(&app.db).await? == super::settings::Backend::Native;
    let sandbox = async {
        // Probed only when native Claude or OpenCode research could run.
        native && (wants(Pick::Sonnet) || wants(Pick::Flash)) && super::sandbox::available().await
    };
    let (flash, codex, claude, sandbox) = tokio::join!(flash, codex, claude, sandbox);
    Ok(Facts {
        native,
        sandbox,
        opencode,
        flash: flash?,
        closed: crate::vault::closed().await,
        codex,
        claude,
    })
}

/// Picks whose stored usage reading is at the reserve.
async fn reserved(app: &App, login: &str, statuses: &[Status]) -> sqlx::Result<Vec<Pick>> {
    let mut out = Vec::new();
    for s in statuses {
        let Some(lead) = &s.lead else { continue };
        if !matches!(lead.provider.as_str(), "codex" | "claude") {
            continue;
        }
        let probe = models::Lead {
            provider: lead.provider.clone(),
            model: lead.resolved.clone().or_else(|| lead.model.clone()),
            effort: lead.effort.clone(),
        };
        if models::reserve::reserved(app, login, &probe).await? {
            out.push(s.pick);
        }
    }
    Ok(out)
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

/// Every default with its status for `login`, plus their pick.
pub(crate) async fn current(
    app: &App,
    login: &str,
    choice: Option<&Choice>,
) -> sqlx::Result<Vec<Status>> {
    let facts = facts(app, login, &picks(choice)).await?;
    known(app, login, choice, &facts).await
}

/// The statuses from facts already gathered, usage applied.
async fn known(
    app: &App,
    login: &str,
    choice: Option<&Choice>,
    facts: &Facts,
) -> sqlx::Result<Vec<Status>> {
    let mut statuses = statuses(facts, choice, &[]);
    let reserved = reserved(app, login, &statuses).await?;
    if !reserved.is_empty() {
        statuses = self::statuses(facts, choice, &reserved);
    }
    Ok(statuses)
}

/// The models a login may pin for `pick`, each with its effort levels, from
/// the lists the harnesses report. Empty when the lead cannot run for them.
pub(crate) fn models(facts: &Facts, pick: Pick) -> Vec<Value> {
    let row = |r: &Row| json!({"id": r.id, "efforts": r.efforts});
    match pick {
        Pick::Flash => match &facts.flash {
            FlashKey::Present(ids) if facts.opencode == OpenCode::Found => ids
                .iter()
                .filter(|id| {
                    id.split_once('/')
                        .is_some_and(|(_, m)| flash_rank(m).is_some())
                })
                .map(|id| json!({"id": id, "efforts": []}))
                .collect(),
            _ => Vec::new(),
        },
        Pick::Sol if facts.codex.connected => facts
            .codex
            .models
            .iter()
            .filter(|r| models::release_family(&r.id) == Some("sol"))
            .map(row)
            .collect(),
        Pick::Sonnet if facts.claude.connected => facts
            .claude
            .models
            .iter()
            .filter(|r| r.id.contains("sonnet"))
            .map(row)
            .collect(),
        _ => Vec::new(),
    }
}

/// The lead for a text of a fixed form: only a harness that holds its model
/// to the schema. OpenCode over ACP passes none on, so it is no lead here.
pub(crate) async fn formed(app: &App, login: &str) -> sqlx::Result<Result<Lead, &'static str>> {
    let choice = choice(app, login).await?.filter(|c| c.lead != Pick::Flash);
    let picks = choice
        .as_ref()
        .map_or(vec![Pick::Sol, Pick::Sonnet], |c| vec![c.lead]);
    let facts = facts(app, login, &picks).await?;
    let mut statuses = known(app, login, choice.as_ref(), &facts).await?;
    statuses.retain(|s| s.pick != Pick::Flash);
    Ok(select(&statuses, choice.as_ref()))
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
    let mut facts = facts(app, login, &picks(choice.as_ref())).await?;
    facts.native = false;
    let statuses = known(app, login, choice.as_ref(), &facts).await?;
    Ok(select(&statuses, choice.as_ref()))
}

fn view(statuses: &[Status], choice: Option<&Choice>) -> Value {
    let leads: Vec<Value> = statuses
        .iter()
        .map(|s| {
            json!({
                "id": s.pick, "label": s.pick.label(), "provider": s.pick.provider(),
                "available": s.reason.is_none(), "reason": s.reason,
                "requested": s.lead.as_ref().map(|l| &l.requested),
                "model": s.lead.as_ref().and_then(|l| l.model.as_ref()),
                "resolved": s.lead.as_ref().and_then(|l| l.resolved.as_ref()),
                "effort": s.lead.as_ref().and_then(|l| l.effort.as_ref()),
            })
        })
        .collect();
    let selected = select(statuses, choice);
    let mut out = json!({
        "choice": choice, "selected": selected.as_ref().ok().map(|l| l.id), "leads": leads,
    });
    if let Err(message) = selected {
        out["message"] = json!(message);
    }
    out
}

/// `GET /api/research/leads`: the three defaults with availability, the
/// fixed reason for each one that cannot run, and which one runs now.
pub(crate) async fn read(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
) -> Api {
    let choice = choice(&app, &login).await?;
    // Show every default even with a pick, so the picker can list them.
    let facts = facts(&app, &login, &Pick::ORDER).await?;
    let mut statuses = known(&app, &login, None, &facts).await?;
    let automatic = statuses.iter().find(|s| s.reason.is_none()).map(|s| s.pick);
    if let Some(c) = &choice {
        let mine = known(&app, &login, Some(c), &facts).await?;
        for s in statuses.iter_mut().filter(|s| s.pick == c.lead) {
            if let Some(m) = mine.iter().find(|m| m.pick == c.lead) {
                *s = m.clone();
            }
        }
    }
    let mut out = view(&statuses, choice.as_ref());
    // Automatic is what the defaults alone would pick.
    out["automatic"] = json!(automatic);
    // What the picker offers for each default, from the live lists.
    for lead in out["leads"].as_array_mut().into_iter().flatten() {
        if let Some(pick) = Pick::ORDER.into_iter().find(|p| lead["id"] == json!(p)) {
            lead["models"] = json!(models(&facts, pick));
        }
    }
    Ok(Json(out))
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
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
            })
        };
        if !syntax(&c.model, 128) || !syntax(&c.effort, 16) {
            return Err(bad(FIELDS));
        }
        let statuses = current(&app, &login, Some(c)).await?;
        let status = statuses.iter().find(|s| s.pick == c.lead);
        // Usage can recover; anything else would make every run fail.
        if let Some(reason) = status.and_then(|s| s.reason).filter(|r| *r != RESERVED) {
            return Err(bad(reason));
        }
    }
    sqlx::query("UPDATE operators SET research_choice=$2 WHERE login=$1")
        .bind(&login)
        .bind(put.choice.as_ref().map(DbJson))
        .execute(&app.db)
        .await?;
    app.private_changed(&login);
    read(State(app), Extension(Operator(login))).await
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
    CLAUDE_OFF,
    NO_SONNET,
    MODEL_GONE,
    EFFORT_GONE,
    RESERVED,
    NO_SANDBOX,
    FIELDS,
];

#[cfg(test)]
mod tests;
