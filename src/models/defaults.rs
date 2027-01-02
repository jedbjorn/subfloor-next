//! What a role runs on while it has no saved preset: the first model in its
//! row this person can use now, with the rest of the row behind it. Models
//! are named by family, so a newer release in the harness's or key's own list
//! is taken without a release of Subfloor.
use super::{Fallback, Lead, catalog, presets::families};
use crate::{
    App,
    changes::{About, What},
    connections,
    runner::opencode::{self, Executable},
    vault::accounts,
};
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    collections::HashMap,
    path::Path,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Family {
    Fable,
    Opus,
    Sonnet,
    Astra,
    Sol,
    KimiPro,
    KimiFlash,
    DeepSeekFlash,
    Glm,
}
use Family::*;

/// Every role's models in order, and their effort. This is the only copy.
const TABLE: [(&str, &str, &[Family]); 6] = [
    ("PLN", "high", &[Fable, Astra, Opus, KimiPro]),
    ("DEV", "high", &[Sol, Opus, DeepSeekFlash]),
    ("REV", "medium", &[Opus, KimiPro, Astra]),
    ("OPS", "medium", &[Opus, Astra, KimiPro]),
    ("ADM", "high", &[Sol, Sonnet, DeepSeekFlash]),
    // The Release audit (src/audit.rs), not a role of a chat.
    ("AUD", "medium", &[Sonnet, Sol, DeepSeekFlash, KimiFlash]),
];

/// Every family that is read from keys.
const KEYED: [Family; 4] = [KimiPro, KimiFlash, DeepSeekFlash, Glm];

/// The open-weight families an audit's attackers come from.
const OPEN: [Family; 3] = [KimiPro, DeepSeekFlash, Glm];

/// The oldest Kimi Pro, Kimi Flash, DeepSeek Flash and GLM these rows accept.
const KIMI_PRO: (u32, u32) = (3, 1);
const KIMI_FLASH: (u32, u32) = (3, 2);
const DEEPSEEK_FLASH: (u32, u32) = (4, 1);
const GLM: (u32, u32) = (5, 0);
/// An id that always means the newest release.
const NEWEST: (u32, u32) = (u32::MAX, u32::MAX);

/// How a person without any usable model gets one.
pub(crate) const CONNECT: &str = "Sign in to Claude Code or Codex in Settings → Connections, or add an Ollama Cloud, DeepSeek or OpenRouter key in Settings → Vault.";

fn row(role: &str) -> Option<(&'static str, &'static [Family])> {
    TABLE
        .iter()
        .find(|(name, ..)| *name == role)
        .map(|(_, effort, families)| (*effort, *families))
}

/// One listed model and its effort levels. `None`: the list does not say.
#[derive(Clone, Debug, PartialEq)]
struct Offer {
    id: String,
    efforts: Option<Vec<String>>,
}

/// The models one person can run now, from the live lists.
#[derive(Clone, Debug, Default, PartialEq)]
struct Have {
    codex: Vec<Offer>,
    claude: Vec<Offer>,
    /// OpenCode ids, `<provider>/<model>`, by preference: 0 Ollama Cloud,
    /// 1 the model's maker, 2 OpenRouter, 3 any other key.
    opencode: Vec<(u8, Offer)>,
}

/// The listed level closest to the one named; the higher of two as close.
/// `None` leaves the level to the harness: the model has none, or OpenCode
/// did not say which it takes.
fn effort(offer: &Offer, wanted: &str, provider: &str) -> Option<String> {
    const ORDER: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];
    let at = |level: &str| ORDER.iter().position(|l| *l == level);
    let Some(levels) = &offer.efforts else {
        return (provider != "opencode").then(|| wanted.to_owned());
    };
    let target = at(wanted)?;
    levels
        .iter()
        .filter_map(|l| Some((at(l)?, l)))
        .min_by_key(|(n, _)| (n.abs_diff(target), Reverse(*n)))
        .map(|(_, l)| l.clone())
}

/// The version in the name of a Kimi `line`, "pro" or "flash"
/// (`kimi-k3.1-pro`, a dated build or tag of it, or the moving `kimi-pro`).
fn kimi(name: &str, line: &str) -> Option<(u32, u32)> {
    let head = name.split_once(':').map_or(name, |(head, _)| head);
    let of_line = |name: &str| name.strip_suffix(line).is_some_and(|n| n.ends_with('-'));
    let head = match head.rsplit_once('-') {
        Some((rest, build)) if of_line(rest) && number(build).is_some() => rest,
        _ => head,
    };
    let rest = head.strip_suffix(line)?.strip_suffix('-')?;
    if rest == "kimi" {
        return Some(NEWEST);
    }
    let version = rest.strip_prefix("kimi-k")?;
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    Some((number(major)?, number(minor)?))
}

/// The version in a GLM name (`glm-5.2`, with or without a tag). Its small
/// and vision variants have more to their names.
fn glm(name: &str) -> Option<(u32, u32)> {
    let head = name.split_once(':').map_or(name, |(head, _)| head);
    let version = head.strip_prefix("glm-")?;
    let (major, minor) = version.split_once('.').unwrap_or((version, "0"));
    Some((number(major)?, number(minor)?))
}

fn number(s: &str) -> Option<u32> {
    (1..=8).contains(&s.len()).then_some(())?;
    s.bytes().all(|b| b.is_ascii_digit()).then_some(())?;
    s.parse().ok()
}

/// A version of `family` this name stands for. The maker's prefix and a
/// closing `-latest` are how gateways write the same names. A free variant
/// may train on what it is sent and is never chosen.
fn version(family: Family, id: &str) -> Option<(u32, u32)> {
    if id.split(['/', ':', '-']).any(|part| part == "free") {
        return None;
    }
    let (_, name) = id.split_once('/')?;
    let name = name.rsplit('/').next()?;
    let (name, tag) = name
        .split_once(':')
        .map_or((name, None), |(n, t)| (n, Some(t)));
    let name = name.strip_suffix("-latest").unwrap_or(name);
    let full = tag.map_or(name.to_owned(), |tag| format!("{name}:{tag}"));
    let (found, floor) = match family {
        KimiPro => (kimi(&full, "pro")?, KIMI_PRO),
        KimiFlash => (kimi(&full, "flash")?, KIMI_FLASH),
        DeepSeekFlash => (crate::research::lead::flash_rank(&full)?, DEEPSEEK_FLASH),
        Glm => (glm(&full)?, GLM),
        _ => return None,
    };
    (found >= floor).then_some(found)
}

fn lead(provider: &str, offer: &Offer, wanted: &str) -> Lead {
    Lead {
        provider: provider.into(),
        model: Some(offer.id.clone()),
        effort: effort(offer, wanted, provider),
    }
}

impl Have {
    fn none(&self) -> bool {
        self.codex.is_empty() && self.claude.is_empty() && self.opencode.is_empty()
    }

    /// The newest listed model of a family, at the wanted effort.
    fn find(&self, family: Family, wanted: &str) -> Option<Lead> {
        let found = match family {
            Astra | Sol => {
                let name = if family == Astra { "astra" } else { "sol" };
                let offer = self
                    .codex
                    .iter()
                    .filter_map(|o| Some((families::version(&o.id, name)?, o)))
                    .max_by_key(|(version, _)| *version)?
                    .1;
                lead("codex", offer, wanted)
            }
            Fable | Opus | Sonnet => {
                let name = match family {
                    Fable => "fable",
                    Opus => "opus",
                    _ => "sonnet",
                };
                // Claude Code keeps the plain name at the newest release.
                let offer = self.claude.iter().find(|o| o.id == name).or_else(|| {
                    self.claude
                        .iter()
                        .filter_map(|o| Some((claude_version(&o.id, name)?, o)))
                        .max_by(|(a, x), (b, y)| a.cmp(b).then(y.id.len().cmp(&x.id.len())))
                        .map(|(_, o)| o)
                })?;
                lead("claude", offer, wanted)
            }
            KimiPro | KimiFlash | DeepSeekFlash | Glm => {
                let mut offers: Vec<_> = self
                    .opencode
                    .iter()
                    .filter_map(|(rank, o)| Some((version(family, &o.id)?, *rank, o)))
                    .collect();
                // A moving id is as new as the newest release anyone lists,
                // so it does not pass the preferred provider by itself.
                let newest = offers
                    .iter()
                    .map(|(v, ..)| *v)
                    .filter(|v| *v != NEWEST)
                    .max()
                    .unwrap_or(NEWEST);
                offers.retain(|(v, ..)| *v == NEWEST || *v == newest);
                let (.., offer) = offers
                    .into_iter()
                    .min_by_key(|(_, rank, o)| (*rank, o.id.len(), &o.id))?;
                lead("opencode", offer, wanted)
            }
        };
        Some(found)
    }

    /// A role's usable models in order.
    fn chain(&self, role: &str) -> Vec<Lead> {
        let Some((wanted, families)) = row(role) else {
            return Vec::new();
        };
        families
            .iter()
            .filter_map(|family| self.find(*family, wanted))
            .collect()
    }
}

/// The version in a full Claude id, `claude-opus-5-5` or `claude-opus-5`,
/// with an optional date.
fn claude_version(id: &str, family: &str) -> Option<(u32, u32)> {
    let rest = id.strip_prefix("claude-")?.strip_prefix(family)?;
    let mut parts = rest.strip_prefix('-')?.split('-').map(number);
    let major = parts.next()??;
    let minor = match parts.next() {
        None => 0,
        Some(n) => n.filter(|n| *n < 1000).unwrap_or(0),
    };
    Some((major, minor))
}

/// The first lead with the rest behind it, in the shape saved presets use.
fn policy(mut leads: Vec<Lead>) -> Option<(Lead, Option<Fallback>)> {
    if leads.is_empty() {
        return None;
    }
    let first = leads.remove(0);
    let rest = (!leads.is_empty()).then(|| Fallback {
        lead: leads.remove(0),
        // OpenCode keys report no usage: the row itself is the choice.
        allow_unknown: true,
        more: leads,
        standard: true,
    });
    Some((first, rest))
}

async fn harness(app: &App, login: &str, provider: &'static str) -> Vec<Offer> {
    let Ok(home) = connections::profile(app, login).await else {
        return Vec::new();
    };
    let (status, mut listing) = tokio::join!(
        connections::provider_status(app, provider, home.as_deref()),
        catalog::listing(app, login, provider, false)
    );
    if status != "connected" {
        return Vec::new();
    }
    if !listing.usable() {
        // Signed in since the list was last read.
        listing = catalog::listing(app, login, provider, true).await;
    }
    if !listing.usable() {
        return Vec::new();
    }
    listing
        .models()
        .iter()
        // An older Claude Code lists nothing. It has Opus and Sonnet, but
        // Fable is not certain there.
        .filter(|m| !(listing.built_in() && m.id() == "fable"))
        .map(|m| Offer {
            id: m.id().into(),
            efforts: m.efforts().map(<[String]>::to_vec),
        })
        .collect()
}

fn rank(account: &accounts::Account) -> u8 {
    let host = reqwest::Url::parse(&account.upstream)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default();
    let of = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    match account.kind {
        "ollama-cloud" => 0,
        "deepseek" => 1,
        _ if of("ollama.com") => 0,
        _ if [
            "deepseek.com",
            "moonshot.ai",
            "moonshot.cn",
            "kimi.com",
            "z.ai",
            "bigmodel.cn",
        ]
        .iter()
        .any(|d| of(d)) =>
        {
            1
        }
        _ if of("openrouter.ai") => 2,
        _ => 3,
    }
}

async fn keys(app: &App, login: &str) -> Vec<(u8, Offer)> {
    if !matches!(opencode::locate(&app.cfg), Executable::Found(_)) {
        return Vec::new();
    }
    let Ok(accounts) = accounts::list(login, None).await else {
        return Vec::new();
    };
    let wanted = |id: &String| KEYED.iter().any(|f| version(*f, id).is_some());
    let found: Vec<(u8, String)> = accounts
        .iter()
        .filter(|a| !a.refused)
        .flat_map(|a| {
            a.model_ids()
                .filter(wanted)
                .map(|id| (rank(a), id))
                .collect::<Vec<_>>()
        })
        .collect();
    if found.is_empty() {
        return Vec::new();
    }
    let mut levels = opencode::levels(&app.cfg, login).await;
    found
        .into_iter()
        .map(|(rank, id)| {
            let efforts = levels.remove(&id);
            (rank, Offer { id, efforts })
        })
        .collect()
}

struct Seen {
    at: Instant,
    have: Have,
}

impl Seen {
    fn informs_launch(&self) -> bool {
        !self.have.none() || self.at.elapsed() < FRESH
    }
}

static SEEN: LazyLock<Mutex<HashMap<String, Seen>>> = LazyLock::new(Mutex::default);
/// Who is being read, and whether something changed meanwhile.
static READING: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Mutex::default);

/// A request for current offerings reads again after this long.
const FRESH: Duration = Duration::from_secs(20);
/// A page someone has open reads again after this long, sooner while nothing
/// is connected.
const SHOWN: Duration = Duration::from_secs(300);
const WAITING: Duration = Duration::from_secs(30);

/// Read what `login` can run now, from cached lists and the CLIs' own
/// sign-in checks. No model turn. True when it changed.
async fn read(app: &App, login: &str) -> (Have, bool) {
    let (codex, claude, opencode) = tokio::join!(
        harness(app, login, "codex"),
        harness(app, login, "claude"),
        keys(app, login)
    );
    let have = Have {
        codex,
        claude,
        opencode,
    };
    let seen = Seen {
        at: Instant::now(),
        have: have.clone(),
    };
    let before = SEEN.lock().unwrap().insert(login.into(), seen);
    let changed = before.is_none_or(|b| b.have != have);
    (have, changed)
}

async fn current(app: &App, login: &str) -> Have {
    let seen = SEEN
        .lock()
        .unwrap()
        .get(login)
        .filter(|s| s.at.elapsed() < FRESH && !s.have.none())
        .map(|s| s.have.clone());
    match seen {
        Some(have) => have,
        None => read(app, login).await.0,
    }
}

pub(crate) fn was_read(login: &str) -> bool {
    SEEN.lock()
        .unwrap()
        .get(login)
        .is_some_and(Seen::informs_launch)
}

pub(crate) fn was_read_for(login: &str, role: &str) -> bool {
    SEEN.lock()
        .unwrap()
        .get(login)
        .is_some_and(|seen| seen.at.elapsed() < FRESH || !seen.have.chain(role).is_empty())
}

/// Reuse what the picker saw. An explicitly named model needs no cold probe.
pub(crate) async fn for_launch(
    app: &App,
    login: &str,
    role: &str,
    explicit: bool,
) -> Option<(Lead, Option<Fallback>)> {
    let known = SEEN
        .lock()
        .unwrap()
        .get(login)
        .map(|seen| (seen.have.clone(), seen.at.elapsed()));
    if let Some((have, age)) = known {
        let picked = policy(have.chain(role));
        if picked.is_some() {
            if age >= SHOWN {
                refresh(app, login);
            }
            return picked;
        }
        if age < FRESH {
            return None;
        }
    }
    if explicit {
        None
    } else {
        choice(app, login, role).await
    }
}

/// What `role` runs on without a saved preset, or `None` when nothing in its
/// row is usable.
pub(crate) async fn choice(app: &App, login: &str, role: &str) -> Option<(Lead, Option<Fallback>)> {
    policy(current(app, login).await.chain(role))
}

/// The open-weight models this person's keys serve, one of each family.
pub(crate) async fn open_weight(app: &App, login: &str) -> Vec<Lead> {
    let have = current(app, login).await;
    OPEN.iter().filter_map(|f| have.find(*f, "high")).collect()
}

/// The same from the last reading, however old, so a page that is read often
/// starts no CLI. An old reading is replaced in the background.
pub(crate) async fn seen(app: &App, login: &str, role: &str) -> Option<(Lead, Option<Fallback>)> {
    shown(app, login);
    let have = SEEN.lock().unwrap().get(login).map(|s| s.have.clone());
    match have {
        Some(have) => policy(have.chain(role)),
        None => choice(app, login, role).await,
    }
}

/// Whether `lead`'s CLI is signed in, or a key serves it.
pub(crate) async fn reachable(app: &App, login: &str, home: Option<&Path>, lead: &Lead) -> bool {
    if lead.provider == "opencode" {
        return !crate::vault::closed().await && opencode_configured(app, login, lead).await;
    }
    connections::provider_status(app, &lead.provider, home).await == "connected"
}

/// OpenCode's executable and key metadata can be checked even while closed.
pub(super) async fn opencode_configured(app: &App, login: &str, lead: &Lead) -> bool {
    opencode::check(&app.cfg, login, None, lead.model.as_deref())
        .await
        .is_ok()
}

pub(crate) async fn vault_waits(app: &App, login: &str, lead: &Lead) -> bool {
    lead.provider == "opencode"
        && crate::vault::closed().await
        && opencode_configured(app, login, lead).await
}

/// The same, and the model is still in its CLI's list.
pub(crate) async fn usable(app: &App, login: &str, home: Option<&Path>, lead: &Lead) -> bool {
    if !reachable(app, login, home, lead).await {
        return false;
    }
    let provider = match lead.provider.as_str() {
        "codex" => "codex",
        "claude" => "claude",
        _ => return true,
    };
    listed(&catalog::listing(app, login, provider, false).await, lead)
}

/// Signed in but without a list now: the turn itself will tell.
pub(super) fn listed(listing: &catalog::Listing, lead: &Lead) -> bool {
    !listing.usable()
        || lead
            .model
            .as_deref()
            .is_none_or(|id| listing.models().iter().any(|m| m.id() == id))
}

/// A short name for one line of text.
pub(crate) fn name(lead: &Lead) -> String {
    let id = lead.model.as_deref().unwrap_or("default");
    match lead.provider.as_str() {
        "claude" => format!("Claude Code {id}"),
        "codex" => format!("Codex {id}"),
        _ => format!("OpenCode {id}"),
    }
}

/// Every role's default for the page, from the last reading. An old or
/// missing one is read in the background, and the page hears of a change.
/// Null on a server that uses the host default instead.
pub(crate) fn shown(app: &App, login: &str) -> Value {
    if !app.cfg.role_defaults() {
        return Value::Null;
    }
    let (have, due) = match SEEN.lock().unwrap().get(login) {
        Some(seen) => {
            let after = if seen.have.none() { WAITING } else { SHOWN };
            (Some(seen.have.clone()), seen.at.elapsed() >= after)
        }
        None => (None, true),
    };
    if due {
        refresh(app, login);
    }
    let Some(have) = have else {
        return json!({"ready":false,"roles":{}});
    };
    let roles: serde_json::Map<String, Value> = TABLE
        .iter()
        .map(|(role, ..)| {
            let (lead, fallback) = policy(have.chain(role)).unzip();
            (
                (*role).to_owned(),
                json!({"lead":lead,"fallback":fallback.flatten()}),
            )
        })
        .collect();
    json!({"ready":true,"roles":roles,"connect":CONNECT})
}

/// Read again in the background, one reading at a time per person. A call
/// during a reading has it read once more.
pub(crate) fn refresh(app: &App, login: &str) {
    if !app.cfg.role_defaults() {
        return;
    }
    {
        let mut reading = READING.lock().unwrap();
        if let Some(again) = reading.get_mut(login) {
            *again = true;
            return;
        }
        reading.insert(login.into(), false);
    }
    let (app, login) = (app.clone(), login.to_owned());
    tokio::spawn(async move {
        loop {
            let (_, changed) = read(&app, &login).await;
            if changed {
                app.private_changed_in(&login, What::about(About::Settings));
            }
            let mut reading = READING.lock().unwrap();
            if reading.insert(login.clone(), false) != Some(true) {
                reading.remove(&login);
                return;
            }
        }
    });
}

/// A connection check found a provider in another state than the last
/// reading: read again, so signing in shows up at once.
pub(crate) fn connected(app: &App, login: &str, provider: &str, connected: bool) {
    let differs = SEEN.lock().unwrap().get(login).is_some_and(|s| {
        let list = match provider {
            "codex" => &s.have.codex,
            "claude" => &s.have.claude,
            _ => return false,
        };
        list.is_empty() == connected && s.at.elapsed() >= Duration::from_secs(5)
    });
    if differs {
        refresh(app, login);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

    fn offer(id: &str, efforts: Option<&[&str]>) -> Offer {
        Offer {
            id: id.into(),
            efforts: efforts.map(|e| e.iter().map(|s| (*s).to_owned()).collect()),
        }
    }

    fn offers(ids: &[&str]) -> Vec<Offer> {
        ids.iter().map(|id| offer(id, Some(&LEVELS))).collect()
    }

    fn keys(ids: &[(u8, &str)]) -> Vec<(u8, Offer)> {
        ids.iter()
            .map(|(rank, id)| (*rank, offer(id, Some(&LEVELS))))
            .collect()
    }

    fn everything() -> Have {
        Have {
            codex: offers(&["gpt-6.2-luna", "gpt-6.2-sol", "gpt-6.3-astra"]),
            claude: offers(&["fable", "opus", "sonnet", "haiku"]),
            opencode: keys(&[
                (0, "ollama-cloud/kimi-k3.1-pro"),
                (0, "ollama-cloud/deepseek-v4.1-flash"),
            ]),
        }
    }

    #[tokio::test]
    async fn a_launch_refreshes_an_old_model_list() -> anyhow::Result<()> {
        use clap::Parser;
        use std::sync::Arc;

        let state = tempfile::tempdir()?;
        let socket = state.path().join("postgres");
        let db = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy_with(sqlx::postgres::PgConnectOptions::new().socket(socket));
        db.close().await;
        let app = App {
            cfg: Arc::new(crate::Config::parse_from([
                "subfloord",
                "--state",
                state.path().to_str().unwrap(),
                "--default-leads",
                "roles",
                "--opencode",
                state.path().join("opencode").to_str().unwrap(),
            ])),
            db,
            events: tokio::sync::broadcast::channel(4).0,
            input: Arc::default(),
            permissions: tokio::sync::watch::channel(()).0,
            markdown: Arc::default(),
            access: Arc::new(std::sync::RwLock::new(connections::Access {
                owner: crate::auth::LOCAL.into(),
                host: None,
                port: None,
                operators: false,
            })),
            harness: Arc::default(),
        };
        let login = "example-launch@example.com";
        let mut events = app.events.subscribe();
        let old = || Seen {
            at: Instant::now() - SHOWN,
            have: Have {
                codex: offers(&["gpt-6.2-sol"]),
                ..Have::default()
            },
        };
        SEEN.lock().unwrap().insert(login.into(), old());
        assert!(was_read_for(login, "DEV"));
        let (lead, _) = for_launch(&app, login, "DEV", false).await.unwrap();
        assert_eq!(lead.model.as_deref(), Some("gpt-6.2-sol"));
        assert!(READING.lock().unwrap().contains_key(login));
        assert!(SEEN.lock().unwrap()[login].at.elapsed() >= SHOWN);

        let other = "example-review@example.com";
        SEEN.lock().unwrap().insert(other.into(), old());
        assert!(!was_read_for(other, "REV"));
        assert!(for_launch(&app, other, "REV", false).await.is_none());
        assert!(SEEN.lock().unwrap()[other].at.elapsed() < FRESH);
        tokio::time::timeout(Duration::from_secs(5), events.recv()).await??;
        SEEN.lock()
            .unwrap()
            .retain(|name, _| name != login && name != other);
        Ok(())
    }

    /// Sonnet, Sol, DeepSeek Flash, Kimi Flash on medium, or the nearest level
    /// above. A Kimi Flash never attacks.
    #[test]
    fn the_release_audit_has_its_own_row() {
        let mut have = everything();
        have.opencode = vec![
            (0, offer("ollama-cloud/kimi-k3.2-flash", Some(&LEVELS))),
            (
                0,
                offer(
                    "ollama-cloud/deepseek-v4.1-flash",
                    Some(&["low", "high", "max"]),
                ),
            ),
        ];
        assert_eq!(
            models(&have, "AUD"),
            [
                "sonnet medium",
                "gpt-6.2-sol medium",
                "ollama-cloud/deepseek-v4.1-flash high",
                "ollama-cloud/kimi-k3.2-flash medium"
            ]
        );
        let attackers: Vec<_> = OPEN.iter().filter_map(|f| have.find(*f, "high")).collect();
        assert_eq!(attackers.len(), 1);
        assert_eq!(
            attackers[0].model.as_deref(),
            Some("ollama-cloud/deepseek-v4.1-flash")
        );
        for (id, found) in [
            ("ollama-cloud/kimi-k3.2-flash:1214", Some((3, 2))),
            ("openrouter/moonshotai/kimi-k3.3-flash", Some((3, 3))),
            ("moonshot/kimi-flash-latest", Some(NEWEST)),
            ("ollama-cloud/kimi-k3.1-flash", None),
            ("ollama-cloud/kimi-k3.2-pro", None),
            ("openrouter/moonshotai/kimi-k3.2-flash:free", None),
        ] {
            assert_eq!(version(KimiFlash, id), found, "{id}");
        }
    }

    /// One of each open family, in the version its key lists newest. Small,
    /// vision and free variants do not count.
    #[test]
    fn attackers_come_from_open_families() {
        let have = Have {
            opencode: keys(&[
                (0, "ollama-cloud/glm-5.2:cloud"),
                (2, "openrouter/z-ai/glm-5.1"),
                (2, "openrouter/z-ai/glm-5.2:free"),
                (0, "ollama-cloud/glm-5.3-air"),
                (0, "ollama-cloud/glm-4.6"),
                (0, "ollama-cloud/deepseek-v4.1-flash"),
            ]),
            ..everything()
        };
        let found: Vec<_> = OPEN
            .iter()
            .filter_map(|f| have.find(*f, "high")?.model)
            .collect();
        assert_eq!(
            found,
            [
                "ollama-cloud/deepseek-v4.1-flash",
                "ollama-cloud/glm-5.2:cloud"
            ]
        );
    }

    fn models(have: &Have, role: &str) -> Vec<String> {
        have.chain(role)
            .into_iter()
            .map(|l| format!("{} {}", l.model.unwrap(), l.effort.unwrap_or("-".into())))
            .collect()
    }

    #[test]
    fn each_role_has_its_row_in_order() {
        let have = everything();
        let kimi = "ollama-cloud/kimi-k3.1-pro";
        let flash = "ollama-cloud/deepseek-v4.1-flash";
        for (role, row) in [
            (
                "PLN",
                vec![
                    "fable high",
                    "gpt-6.3-astra high",
                    "opus high",
                    &format!("{kimi} high"),
                ],
            ),
            (
                "DEV",
                vec!["gpt-6.2-sol high", "opus high", &format!("{flash} high")],
            ),
            (
                "REV",
                vec![
                    "opus medium",
                    &format!("{kimi} medium"),
                    "gpt-6.3-astra medium",
                ],
            ),
            (
                "OPS",
                vec![
                    "opus medium",
                    "gpt-6.3-astra medium",
                    &format!("{kimi} medium"),
                ],
            ),
            (
                "ADM",
                vec!["gpt-6.2-sol high", "sonnet high", &format!("{flash} high")],
            ),
        ] {
            assert_eq!(models(&have, role), row, "{role}");
            let (first, rest) = policy(have.chain(role)).unwrap();
            let rest = rest.unwrap();
            assert_eq!(first, have.chain(role)[0]);
            assert!(rest.standard && rest.allow_unknown);
            assert!(rest.leads().eq(&have.chain(role)[1..]), "{role}");
        }
        assert!(have.chain("XYZ").is_empty());
    }

    #[test]
    fn a_role_takes_the_next_model_it_can_use() {
        // Every subset of what is connected keeps the row's order.
        let all = everything();
        for role in ["PLN", "DEV", "REV", "OPS", "ADM", "AUD"] {
            for mask in 0..8 {
                let mut have = all.clone();
                let mut gone = Vec::new();
                if mask & 1 == 0 {
                    have.codex.clear();
                    gone.push("codex");
                }
                if mask & 2 == 0 {
                    have.claude.clear();
                    gone.push("claude");
                }
                if mask & 4 == 0 {
                    have.opencode.clear();
                    gone.push("opencode");
                }
                let mut left = all.chain(role);
                left.retain(|l| !gone.contains(&l.provider.as_str()));
                assert_eq!(have.chain(role), left, "{role} without {gone:?}");
                assert_eq!(policy(have.chain(role)).is_none(), mask == 0);
            }
        }
        // Signed in, but the model is not in the list.
        let mut have = all;
        have.claude = offers(&["opus", "sonnet"]);
        assert_eq!(models(&have, "PLN")[0], "gpt-6.3-astra high");
        // One usable model stands alone.
        have.claude.clear();
        have.opencode.clear();
        let (lead, fallback) = policy(have.chain("DEV")).unwrap();
        assert_eq!(lead.model.as_deref(), Some("gpt-6.2-sol"));
        assert!(fallback.is_none());
    }

    #[test]
    fn the_newest_version_in_the_list_is_taken() {
        let have = Have {
            codex: offers(&[
                "gpt-6.2-sol",
                "gpt-6.10-sol",
                "gpt-6.3-sol",
                "gpt-6.3-astra",
                "gpt-7-astra",
            ]),
            claude: offers(&[
                "claude-opus-5-5",
                "claude-opus-5-6-20261201",
                "claude-opus-5",
                "claude-sonnet-5-6",
            ]),
            opencode: keys(&[
                (0, "ollama-cloud/kimi-k3.1-pro"),
                (0, "ollama-cloud/kimi-k3.2-pro"),
                (0, "ollama-cloud/deepseek-v4.1-flash:1017"),
                (0, "ollama-cloud/deepseek-v4.1-flash:1214"),
                (0, "ollama-cloud/deepseek-v4-flash"),
            ]),
        };
        let model = |family| have.find(family, "high").and_then(|l| l.model);
        assert_eq!(model(Sol).as_deref(), Some("gpt-6.10-sol"));
        assert_eq!(model(Astra).as_deref(), Some("gpt-7-astra"));
        assert_eq!(model(Opus).as_deref(), Some("claude-opus-5-6-20261201"));
        assert_eq!(model(Sonnet).as_deref(), Some("claude-sonnet-5-6"));
        assert_eq!(model(Fable), None);
        assert_eq!(
            model(KimiPro).as_deref(),
            Some("ollama-cloud/kimi-k3.2-pro")
        );
        assert!(model(DeepSeekFlash).unwrap().contains("v4.1-flash"));
        // A name Claude Code keeps current passes any number.
        let mut have = have;
        have.claude.extend(offers(&["opus"]));
        let opus = have.find(Opus, "high").unwrap();
        assert_eq!(opus.model.as_deref(), Some("opus"));
    }

    #[test]
    fn older_free_and_other_models_are_never_taken() {
        for id in [
            "opencode/deepseek-v4.1-flash-free",
            "openrouter/moonshotai/kimi-k3.1-pro:free",
            "openrouter/free/kimi-k3.1-pro",
            "free/kimi-k3.1-pro",
            "ollama-cloud/kimi-k3-pro",
            "ollama-cloud/kimi-k2.6",
            "ollama-cloud/kimi-k3.1",
            "ollama-cloud/deepseek-v4-flash",
            "ollama-cloud/deepseek-v4.1-pro",
        ] {
            let have = Have {
                opencode: keys(&[(0, id)]),
                ..Have::default()
            };
            assert_eq!(have.find(KimiPro, "high"), None, "{id}");
            assert_eq!(have.find(DeepSeekFlash, "high"), None, "{id}");
        }
    }

    #[test]
    fn providers_are_preferred_in_order() {
        let mut listed = vec![
            (3, "gateway/deepseek-v4.1-flash"),
            (2, "openrouter/~deepseek/deepseek-flash-latest:tee"),
            (2, "openrouter/~deepseek/deepseek-flash-latest"),
            (1, "deepseek/deepseek-flash"),
            (0, "ollama-cloud/deepseek-v4.1-flash:1214"),
            (0, "ollama-cloud/deepseek-v4.1-flash"),
        ];
        // Each stays the choice until its key is gone.
        while let Some(&(rank, expected)) = listed.last() {
            let have = Have {
                opencode: keys(&listed),
                ..Have::default()
            };
            let found = have.find(DeepSeekFlash, "high").unwrap();
            assert_eq!(found.model.as_deref(), Some(expected));
            assert_eq!(found.provider, "opencode");
            listed.retain(|(r, _)| *r != rank);
        }
        let have = Have {
            opencode: keys(&[
                (2, "openrouter/~moonshotai/kimi-pro-latest"),
                (2, "openrouter/moonshotai/kimi-k3.1-pro"),
                (1, "moonshot/kimi-k3.1-pro"),
            ]),
            ..Have::default()
        };
        let found = have.find(KimiPro, "high").unwrap();
        assert_eq!(found.model.as_deref(), Some("moonshot/kimi-k3.1-pro"));
    }

    #[test]
    fn a_missing_effort_takes_the_nearest() {
        for (levels, wanted, expected) in [
            (&["low", "medium", "high"][..], "high", Some("high")),
            (&["low", "medium"], "high", Some("medium")),
            (&["low", "max"], "high", Some("max")),
            (&["low", "high"], "medium", Some("high")),
            (&["minimal", "xhigh"], "medium", Some("xhigh")),
            (&["none", "thinking"], "high", None),
            (&[], "high", None),
        ] {
            let offer = offer("m", Some(levels));
            for provider in ["codex", "claude", "opencode"] {
                assert_eq!(
                    effort(&offer, wanted, provider).as_deref(),
                    expected,
                    "{levels:?} {wanted}"
                );
            }
        }
        let silent = offer("m", None);
        assert_eq!(effort(&silent, "high", "claude").as_deref(), Some("high"));
        assert_eq!(effort(&silent, "high", "opencode"), None);
    }
}
