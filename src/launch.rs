//! A role opens the launch form for the person. In an Ask the person
//! started, the role may end its reply with one `subfloor-launch` block: a
//! kind of work and the option values it gathered from the conversation.
//! The host checks every value against what this person and project can
//! launch, drops or corrects the rest with a short note and saves the result
//! on the turn (`launch_proposals`). The web app opens the form with it.
//!
//! A proposal starts nothing. The person's confirm in the form is an
//! ordinary launch request of their own (`api::submit`), checked there in
//! full; it names the proposal so one proposal starts work at most once.
//!
//! A switch that grants something only the person can grant (merging, and
//! any switch this file does not know) is never turned on by a model's
//! word. It is carried as granted only with the person's own words, found
//! in what they typed in this chat and shown to them in the form; otherwise
//! it arrives turned off and marked as suggested.
//!
//! New work is planned first, so PLN opens a mini-sprint and, in a Team
//! project, a sprint. DEV and ADM open a quick fix. REV opens nothing.
//! Everything runs as DEV work.
use crate::{App, blocks, blocks::Block, handoff};
use serde_json::{Map, Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

const FENCE: &str = "subfloor-launch";
/// The request the guidance shows as its example. A reply that only repeats
/// the instructions must not open the form.
const EXAMPLE: &str = "What to change, in the person's terms.";
/// The longest request and criteria together, as a launch accepts.
const REQUEST: usize = 32768;
/// The longest quote of the person's words kept with a grant.
const QUOTE: usize = 160;
/// Open features named in a turn's instructions.
const FEATURES: i64 = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Quick,
    Mini,
    Sprint,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Self::Quick => "quick-fix",
            Self::Mini => "mini-sprint",
            Self::Sprint => "sprint",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Quick => "a quick fix",
            Self::Mini => "a mini-sprint",
            Self::Sprint => "a sprint",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let key: String = text
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match key.as_str() {
            "quickfix" | "quick" => Some(Self::Quick),
            "minisprint" | "mini" => Some(Self::Mini),
            "sprint" => Some(Self::Sprint),
            _ => None,
        }
    }

    /// The seats this kind fills, each with a preset of its own.
    fn seats(self) -> &'static [&'static str] {
        match self {
            Self::Quick => &["DEV"],
            Self::Mini | Self::Sprint => &["PLN", "DEV", "REV"],
        }
    }
}

/// The kinds a role's chat may open. `web/src/launchOptions.ts` has the same.
fn kinds(role: &str, team: bool) -> &'static [Kind] {
    match (role, team) {
        ("DEV" | "ADM", _) => &[Kind::Quick],
        ("PLN", true) => &[Kind::Mini, Kind::Sprint],
        ("PLN", false) => &[Kind::Mini],
        _ => &[],
    }
}

/// An on or off launch option a proposal may carry. `field` is the launch
/// request's own name for it. A `grant` gives something only the person can
/// give. To add a switch, add a row here and one in `web/src/launchOptions.ts`.
struct Switch {
    key: &'static str,
    field: &'static str,
    kinds: &'static [Kind],
    grant: bool,
}

const SWITCHES: &[Switch] = &[
    Switch {
        key: "live_drive",
        field: "live_drive",
        kinds: &[Kind::Mini, Kind::Sprint],
        grant: false,
    },
    Switch {
        key: "repair",
        field: "repairs",
        kinds: &[Kind::Mini, Kind::Sprint],
        grant: false,
    },
    Switch {
        key: "wake",
        field: "wake_on_jobs",
        kinds: &[Kind::Quick],
        grant: false,
    },
    Switch {
        key: "merge",
        field: "merge_approved",
        kinds: &[Kind::Sprint],
        grant: true,
    },
    // Deliver without stopping to ask, with Full access: the person's call.
    Switch {
        key: "yolo",
        field: "yolo",
        kinds: &[Kind::Mini, Kind::Sprint],
        grant: true,
    },
];

fn switch(key: &str) -> Option<&'static Switch> {
    SWITCHES.iter().find(|s| s.key == key || s.field == key)
}

/// What a role that starts work reads once, at the start of a session. REV
/// judges it and gets no launch form.
pub(crate) fn guidance(role: &str) -> String {
    let block = |kind: Kind| {
        format!(
            "add this block to your final reply.\n```{FENCE}\n{{\"kind\":\"{}\",\"request\":\"{EXAMPLE}\"}}\n```\n",
            kind.key()
        )
    };
    const SHARED: &str = "Leave out what was not discussed: the person's defaults fill it.";
    const PERSON: &str = "The person checks the form and starts the work; do not tell them which buttons to press or settings to type. The latest \"Launch form now\" line in this chat says what you can open; without one, you cannot.\n";
    match role {
        "PLN" => format!(
            "Launch form. You start new work, once the person and you agree on its spec: open the launch form already filled in, {}Kinds: mini-sprint (one piece of work: DEV builds it, REV reviews, you conclude) and, in a Team project, sprint (planned again in detail, built in units). Nobody plans a mini-sprint again: its request is the agreed spec, whole. Optional: \"criteria\" (how to tell it works), \"feature\" (a roadmap number), \"presets\" such as {{\"DEV\":\"quick\"}} (quick, medium or big for each seat), \"units\" (1 to 10, for a sprint), \"options\" such as {{\"live_drive\":true}}. {SHARED} An option that grants something counts only with the person's own words, copied exactly: {{\"merge\":{{\"said\":\"<their words>\"}}}}. If the scope looks too large or too hard for one launch, say so and propose the best approach first; the person decides. {PERSON}",
            block(Kind::Mini)
        ),
        "DEV" | "ADM" => format!(
            "Launch form. When there is a fix or a described change to make, open the launch form already filled in, {}DEV builds it. Optional: \"feature\" (a roadmap number), \"presets\" such as {{\"DEV\":\"quick\"}} (quick, medium or big). {SHARED} {PERSON}",
            block(Kind::Quick)
        ),
        _ => String::new(),
    }
}

/// What this turn can open: the kinds, the switches, the person's sprint
/// default and the open features. Empty when the role can open nothing, and
/// when the native session this turn resumes was last told the same.
pub(crate) async fn now(app: &App, run: Uuid, session: Option<Uuid>) -> anyhow::Result<String> {
    let line = line(app, run).await?;
    if line.is_empty() {
        return Ok(line);
    }
    // One row for each turn that was told. A resumed session reads the line
    // again only when it changed, so a long chat does not repeat it.
    let told = sqlx::query_scalar::<_, bool>(
        "INSERT INTO launch_lines(run_id,digest) SELECT $1,md5($3)
         WHERE $2::uuid IS NULL OR md5($3) IS DISTINCT FROM (
             SELECT l.digest FROM launch_lines l JOIN runs r ON r.id=l.run_id
             WHERE r.session_id=$2 AND r.conversation_id=(SELECT conversation_id FROM runs WHERE id=$1)
             ORDER BY r.created_at DESC,r.id DESC LIMIT 1)
         ON CONFLICT (run_id) DO UPDATE SET digest=EXCLUDED.digest RETURNING true",
    )
    .bind(run)
    .bind(session)
    .bind(&line)
    .fetch_optional(&app.db)
    .await?;
    Ok(if told.is_some() { line } else { String::new() })
}

async fn line(app: &App, run: Uuid) -> anyhow::Result<String> {
    let Some(facts) = Facts::load(&app.db, run).await? else {
        return Ok(String::new());
    };
    let allowed = kinds(&facts.role, facts.team);
    if allowed.is_empty() {
        return Ok(String::new());
    }
    let list = |items: Vec<&str>| items.join(", ");
    let mut line = format!(
        "Launch form now: {}.",
        list(allowed.iter().map(|k| k.key()).collect())
    );
    let offered = |s: &&Switch| {
        s.kinds.iter().any(|k| allowed.contains(k))
            && (s.key != "live_drive" || facts.drive)
            && (s.key != "merge" || facts.github)
    };
    let plain: Vec<_> = SWITCHES
        .iter()
        .filter(|s| !s.grant)
        .filter(offered)
        .collect();
    let grants: Vec<_> = SWITCHES
        .iter()
        .filter(|s| s.grant)
        .filter(offered)
        .collect();
    if !plain.is_empty() {
        line += &format!(" Options: {}.", list(plain.iter().map(|s| s.key).collect()));
    }
    if !grants.is_empty() {
        line += &format!(
            " Grants, in the person's words only: {}.",
            list(grants.iter().map(|s| s.key).collect())
        );
    }
    if !facts.check {
        line += " No dev check is saved, so review cannot run yet.";
    }
    if allowed.contains(&Kind::Sprint)
        && let Some(units) = facts.units
    {
        line += &format!(" Their sprint default: {units} DEV unit(s).");
    }
    let features = sqlx::query_as::<_, (i32, String, i64)>(
        "SELECT n.number,f.title,count(*) OVER() FROM features f
         JOIN feature_numbers n ON n.feature_id=f.id
         WHERE f.project_id=$1 AND f.status NOT IN ('shipped','retired')
         ORDER BY f.id IS NOT DISTINCT FROM $2 DESC,f.status='in_progress' DESC,f.status='next' DESC,
                  f.updated_at DESC,n.number LIMIT $3",
    )
    .bind(facts.project)
    .bind(facts.feature)
    .bind(FEATURES)
    .fetch_all(&app.db)
    .await?;
    if let Some((_, _, total)) = features.first() {
        let names: Vec<_> = features
            .iter()
            .map(|(number, title, _)| {
                let cut: String = title.chars().take(48).collect();
                let more = if cut.len() < title.len() { "…" } else { "" };
                format!("#{number} {cut}{more}")
            })
            .collect();
        line += &format!(" Open features: {}", names.join("; "));
        let more = total - features.len() as i64;
        if more > 0 {
            line += &format!("; {more} more on the roadmap");
        }
        line.push('.');
    }
    line.push('\n');
    Ok(line)
}

/// What the host knows about the turn that proposes.
struct Facts {
    project: Uuid,
    conversation: Uuid,
    role: String,
    /// The feature the chat works on, if any.
    feature: Option<Uuid>,
    team: bool,
    /// A dev check is saved.
    check: bool,
    /// A Live drive scenario is saved.
    drive: bool,
    /// GitHub is connected, so there is something to merge.
    github: bool,
    /// The person's saved sprint default, if any.
    units: Option<i64>,
}

impl Facts {
    async fn load(db: &sqlx::PgPool, run: Uuid) -> sqlx::Result<Option<Self>> {
        let row = sqlx::query_as::<_, (Uuid, Uuid, String, Option<Uuid>, String, bool, bool, bool, Option<i64>)>(
            "SELECT c.project_id,c.id,c.role,r.feature_id,p.mode,btrim(p.verify)<>'',
                    btrim(coalesce(p.live_drive,''))<>'',
                    EXISTS(SELECT FROM github_projects g WHERE g.project_id=p.id AND g.repository<>''),
                    (SELECT (d.policies#>>'{sprint,max_units}')::bigint FROM delivery_defaults d
                     WHERE d.project_id=p.id AND d.login=c.owner_login)
             FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN projects p ON p.id=c.project_id WHERE r.id=$1",
        )
        .bind(run)
        .fetch_optional(db)
        .await?;
        Ok(row.map(
            |(project, conversation, role, feature, mode, check, drive, github, units)| Self {
                project,
                conversation,
                role,
                feature,
                team: crate::team::is_team(&mode),
                check,
                drive,
                github,
                units,
            },
        ))
    }
}

/// The feature a proposal names, as the project has it.
enum Feature {
    None,
    Unknown(String),
    Closed(i32, String),
    Open(Uuid, i32, String),
}

async fn feature(db: &sqlx::PgPool, project: Uuid, named: Option<&Value>) -> sqlx::Result<Feature> {
    let Some(named) = named.filter(|v| !v.is_null()) else {
        return Ok(Feature::None);
    };
    let text = match named {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().trim_start_matches('#').to_owned(),
        _ => return Ok(Feature::Unknown("that feature".into())),
    };
    let Ok(number) = text.parse::<i32>() else {
        let short: String = text.chars().take(40).collect();
        return Ok(Feature::Unknown(format!("“{short}”")));
    };
    let row = sqlx::query_as::<_, (Uuid, String, String)>(
        "SELECT f.id,f.title,f.status FROM feature_numbers n JOIN features f ON f.id=n.feature_id
         WHERE n.project_id=$1 AND n.number=$2",
    )
    .bind(project)
    .bind(number)
    .fetch_optional(db)
    .await?;
    Ok(match row {
        None => Feature::Unknown(format!("#{number}")),
        Some((_, _, status)) if matches!(status.as_str(), "shipped" | "retired") => {
            Feature::Closed(number, status)
        }
        Some((id, title, _)) => Feature::Open(id, number, title),
    })
}

/// The open feature a chat works on.
async fn on(db: &sqlx::PgPool, feature: Option<Uuid>) -> sqlx::Result<Feature> {
    let row = sqlx::query_as::<_, (Uuid, i32, String)>(
        "SELECT f.id,n.number,f.title FROM features f JOIN feature_numbers n ON n.feature_id=f.id
         WHERE f.id=$1 AND f.status NOT IN ('shipped','retired')",
    )
    .bind(feature)
    .fetch_optional(db)
    .await?;
    Ok(row.map_or(Feature::None, |(id, number, title)| {
        Feature::Open(id, number, title)
    }))
}

/// What the person typed in this chat: their Asks and live updates, without
/// quoted lines and without a result handed over from another role. A launch
/// started from a proposal, a sprint scope or a woken turn is not their text.
async fn words(db: &sqlx::PgPool, conversation: Uuid, run: Uuid) -> sqlx::Result<Vec<String>> {
    let rows = sqlx::query_scalar::<_, String>(
        "WITH own AS (
            SELECT r.id,r.prompt,r.created_at FROM runs r
            WHERE r.conversation_id=$1 AND r.kind='ask' AND r.role_message IS NULL AND r.job_parent IS NULL
              AND NOT EXISTS(SELECT FROM spec_reviews s WHERE s.run_id=r.id)
              AND NOT EXISTS(SELECT FROM stream_splits s WHERE s.run_id=r.id)
            ORDER BY r.created_at DESC,r.id DESC LIMIT 30)
         SELECT prompt FROM own UNION ALL
         SELECT i.body FROM run_inputs i JOIN own ON own.id=i.run_id",
    )
    .bind(conversation)
    .fetch_all(db)
    .await?;
    let offered = handoff::lines(db, run).await?;
    Ok(rows.iter().map(|text| own_text(text, &offered)).collect())
}

/// A prompt without the lines it quotes, the context a handoff appended and
/// the line a role wrote for its draft (`offered`).
pub(crate) fn own_text(prompt: &str, offered: &[String]) -> String {
    let own = prompt
        .split("\n\nUnverified context from ")
        .next()
        .unwrap_or_default();
    own.lines()
        .filter(|line| {
            !line.trim_start().starts_with('>') && !offered.iter().any(|o| o == line.trim())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn fold(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace(['\u{2018}', '\u{2019}'], "'")
        .replace(['\u{201c}', '\u{201d}'], "\"")
}

/// Whether `quote` is something the person wrote: whole words of one of
/// their messages, case, spacing and the style of quotation marks aside.
fn said(words: &[String], quote: &str) -> bool {
    (3..=QUOTE * 4).contains(&quote.len()) && words.iter().any(|text| holds(text, quote, 3))
}

/// Whether `text` holds `quote` as whole words of at least `min` characters.
pub(crate) fn holds(text: &str, quote: &str, min: usize) -> bool {
    let quote = fold(quote.trim_matches(|c: char| !c.is_alphanumeric()));
    if quote.chars().count() < min.max(1) {
        return false;
    }
    let text = fold(text);
    text.match_indices(&quote).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + quote.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

fn workload(value: &Value) -> Option<&'static str> {
    let key: String = value
        .as_str()?
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match key.as_str() {
        "quick" | "quickfix" => Some("quick"),
        "medium" | "mediumfeature" => Some("medium"),
        "big" | "somethingbig" => Some("big"),
        _ => None,
    }
}

/// The checked proposal, or why the form does not open. `accepts` says
/// whether the launch request has an on/off field of a given name.
fn check(
    draft: &Map<String, Value>,
    facts: &Facts,
    named: Feature,
    words: &[String],
    accepts: impl Fn(&str) -> bool,
) -> Result<Value, String> {
    let mut notes: Vec<String> = Vec::new();
    let role = facts.role.as_str();
    let allowed = kinds(role, facts.team);
    if allowed.is_empty() {
        return Err(format!("{role} starts no work in this project."));
    }
    let asked = draft
        .get("kind")
        .and_then(Value::as_str)
        .and_then(Kind::parse)
        .ok_or("choose quick-fix, mini-sprint or sprint.")?;
    // The nearest kind this role opens. DEV's planned work comes here only
    // after the person chose to go on without PLN (`propose`).
    let kind = match (asked, allowed) {
        _ if allowed.contains(&asked) => asked,
        (Kind::Sprint, _) if allowed.contains(&Kind::Mini) => {
            notes.push("Sprints need a Team project. Opened as a mini-sprint.".into());
            Kind::Mini
        }
        _ => {
            let nearest = allowed[0];
            notes.push(format!("{role} opens {}.", nearest.name()));
            nearest
        }
    };
    let text = |key: &str| {
        draft
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
    };
    let (mut request, mut criteria) = (text("request").to_owned(), text("criteria"));
    // The form of a quick fix has one field.
    if kind == Kind::Quick && !request.is_empty() && !criteria.is_empty() {
        request += &format!("\n\nAcceptance criteria\n{criteria}");
        criteria = "";
    }
    if request.len() + criteria.len() > REQUEST {
        return Err("shorten the request to 32 KiB.".into());
    }
    let mut proposal = Map::new();
    proposal.insert("kind".into(), kind.key().into());
    match named {
        Feature::None => {}
        Feature::Unknown(what) => notes.push(format!("No feature {what} here. Left unattached.")),
        Feature::Closed(number, status) => {
            notes.push(format!("Feature #{number} is {status}. Left unattached."))
        }
        Feature::Open(id, number, title) => {
            proposal.insert(
                "feature".into(),
                json!({"id":id,"number":number,"title":title}),
            );
        }
    }
    let attached = proposal.contains_key("feature");
    // A sprint for a feature can take its scope from the card.
    if request.is_empty() && !(attached && kind == Kind::Sprint) {
        return Err("say what to do in \"request\".".into());
    }
    proposal.insert("request".into(), request.into());
    if !criteria.is_empty() {
        proposal.insert("criteria".into(), criteria.into());
    }
    let mut presets = Map::new();
    if let Some(chosen) = draft.get("presets").and_then(Value::as_object) {
        for (seat, value) in chosen {
            let seat = seat.trim().to_ascii_uppercase();
            let Some(seat) = kind.seats().iter().find(|s| **s == seat) else {
                notes.push(format!("{} has no {seat} seat.", capital(kind.name())));
                continue;
            };
            match workload(value) {
                Some(preset) => {
                    presets.insert((*seat).into(), preset.into());
                }
                None => notes.push(format!(
                    "{seat} preset is quick, medium or big. Kept your default."
                )),
            }
        }
    }
    if !presets.is_empty() {
        proposal.insert("presets".into(), presets.into());
    }
    if kind == Kind::Sprint
        && let Some(units) = draft.get("units").filter(|v| !v.is_null())
    {
        let max = i64::from(crate::delivery::MAX_UNITS);
        match units.as_i64() {
            Some(n) if (1..=max).contains(&n) => {
                proposal.insert("units".into(), n.into());
            }
            Some(n) if n > max => {
                notes.push(format!("A sprint has up to {max} DEV units."));
                proposal.insert("units".into(), max.into());
            }
            _ => notes.push("Units are 1 to 10. Kept your default.".into()),
        }
    }
    let (mut options, mut grants, mut suggested) = (Map::new(), Map::new(), Vec::new());
    for (key, value) in draft
        .get("options")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let known = switch(key);
        let name = known.map_or(key.as_str(), |s| s.key);
        let quote = value.get("said").and_then(Value::as_str);
        let Some(on) = value.as_bool().or(quote.map(|_| true)) else {
            notes.push(format!("“{name}” is on or off. Left as it was."));
            continue;
        };
        let grant = match known {
            Some(s) if !s.kinds.contains(&kind) => {
                notes.push(format!("“{name}” does not apply to {}.", kind.name()));
                continue;
            }
            Some(s) => s.grant,
            // A switch this file does not know: only one the launch request
            // reads, and always as something the person has to grant.
            None if accepts(key) => true,
            None => {
                notes.push(format!("“{name}” is not a launch option."));
                continue;
            }
        };
        if on && name == "live_drive" && !facts.drive {
            notes.push("Live drive is not set up on this dev target. Left off.".into());
            continue;
        }
        if on && name == "merge" && !facts.github {
            notes.push("GitHub is not connected, so nothing merges.".into());
            continue;
        }
        if !grant {
            options.insert(name.into(), on.into());
        } else if on {
            match quote.filter(|q| said(words, q)) {
                Some(q) => {
                    let kept: String = q.trim().chars().take(QUOTE).collect();
                    grants.insert(name.into(), kept.into());
                }
                None if !suggested.iter().any(|s| s == name) => suggested.push(Value::from(name)),
                None => {}
            }
        }
    }
    for (key, value) in [
        ("options", Value::Object(options)),
        ("grants", Value::Object(grants)),
    ] {
        if value.as_object().is_some_and(|m| !m.is_empty()) {
            proposal.insert(key.into(), value);
        }
    }
    if !suggested.is_empty() {
        proposal.insert("suggested".into(), suggested.into());
    }
    if !notes.is_empty() {
        proposal.insert("notes".into(), notes.into());
    }
    Ok(Value::Object(proposal))
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// The reply without its launch blocks, and each block.
fn extract(answer: &str) -> (String, Vec<Option<Map<String, Value>>>) {
    blocks::take(answer, FENCE, |json| {
        match serde_json::from_str::<Map<String, Value>>(json) {
            Ok(d) if d.get("request").and_then(Value::as_str) == Some(EXAMPLE) => Block::Example,
            parsed => Block::Read(parsed.ok()),
        }
    })
}

/// After a project role's turn: take the launch block out of the reply and,
/// when this turn may propose (`accept`), save what the form opens with.
/// Returns the reply without the block, with one line when the form did not
/// open. A turn that stops on a question for the person opens no form.
pub(crate) async fn after_turn(
    app: &App,
    run: Uuid,
    answer: &str,
    accept: bool,
    question: bool,
    accepts: impl Fn(&str) -> bool,
) -> String {
    let (mut text, mut blocks) = extract(answer);
    if blocks.is_empty() || question || crate::checkin::question(&text).is_some() {
        return text;
    }
    let extra = blocks.len() > 1;
    let result = match blocks.swap_remove(0) {
        _ if !accept => Err("only in an Ask you started.".to_owned()),
        None => Err("use one JSON object with kind and request.".to_owned()),
        Some(draft) => propose(app, run, &draft, accepts).await,
    };
    let line = match result {
        Ok(Proposed::Form) if extra => Some("One launch form a turn. Opened the first.".to_owned()),
        Ok(Proposed::Form) => None,
        Ok(Proposed::Offer) => Some("New work is planned with PLN first.".to_owned()),
        Err(why) => Some(format!("Launch form not opened: {why}")),
    };
    // A reply that was only the block still answers in the chat, so the turn
    // counts as answered and the chat keeps its session.
    if text.is_empty() && line.is_none() {
        text = "The launch form is ready.".into();
    }
    if let Some(line) = line {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&line);
    }
    text
}

enum Proposed {
    /// The form opens with it.
    Form,
    /// DEV or ADM proposed planned work: the person can take it to PLN.
    Offer,
}

async fn propose(
    app: &App,
    run: Uuid,
    draft: &Map<String, Value>,
    accepts: impl Fn(&str) -> bool,
) -> Result<Proposed, String> {
    const UNAVAILABLE: &str = "the server could not save it. Ask again.";
    let unavailable = |_| UNAVAILABLE.to_owned();
    let facts = Facts::load(&app.db, run)
        .await
        .map_err(unavailable)?
        .ok_or(UNAVAILABLE)?;
    // A session that began before PLN took over planned work still proposes
    // it. Offer PLN once, with what it wrote. A person who was offered that
    // and went on here gets the work as a quick fix.
    let text = |key: &str| draft.get(key).and_then(Value::as_str).unwrap_or_default();
    let planned = matches!(facts.role.as_str(), "DEV" | "ADM")
        && Kind::parse(text("kind")).is_some_and(|k| k != Kind::Quick)
        && !text("request").trim().is_empty();
    if planned
        && handoff::made(&app.db, run)
            .await
            .map_err(unavailable)?
            .is_none()
    {
        let offer = handoff::planned(text("request"), text("criteria"));
        handoff::save(&app.db, run, &offer)
            .await
            .map_err(unavailable)?;
        return Ok(Proposed::Offer);
    }
    let named = match feature(&app.db, facts.project, draft.get("feature"))
        .await
        .map_err(unavailable)?
    {
        // A chat on a feature is about it, also when the block does not say.
        Feature::None => on(&app.db, facts.feature).await.map_err(unavailable)?,
        named => named,
    };
    let words = words(&app.db, facts.conversation, run)
        .await
        .map_err(unavailable)?;
    let proposal = check(draft, &facts, named, &words, accepts)?;
    sqlx::query(
        "INSERT INTO launch_proposals(run_id,proposal) VALUES($1,$2)
         ON CONFLICT (run_id) DO UPDATE SET proposal=excluded.proposal WHERE launch_proposals.launched_run IS NULL",
    )
    .bind(run)
    .bind(&proposal)
    .execute(&app.db)
    .await
    .map_err(unavailable)?;
    Ok(Proposed::Form)
}

/// The person's launch names the proposal it came from. Record the run, in
/// the launch transaction: a proposal that already started work, or that a
/// later turn of its chat replaced, starts nothing more.
pub(crate) async fn launched(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    login: &str,
    proposal: Uuid,
    run: Uuid,
) -> crate::Api<()> {
    let recorded = sqlx::query(
        "UPDATE launch_proposals p SET launched_run=$4 FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE p.run_id=$3 AND r.id=p.run_id AND c.project_id=$1 AND c.owner_login=$2 AND p.launched_run IS NULL
           AND NOT EXISTS(SELECT FROM launch_proposals n JOIN runs later ON later.id=n.run_id
               WHERE later.conversation_id=r.conversation_id AND (later.created_at,later.id)>(r.created_at,r.id))",
    )
    .bind(project)
    .bind(login)
    .bind(proposal)
    .bind(run)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if recorded == 0 {
        return Err(crate::conflict(
            "This proposal already started work or was replaced. Check the chat.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(role: &str, team: bool) -> Facts {
        Facts {
            project: Uuid::nil(),
            conversation: Uuid::nil(),
            role: role.into(),
            feature: None,
            team,
            check: true,
            drive: true,
            github: true,
            units: None,
        }
    }

    fn draft(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn open() -> Feature {
        Feature::Open(Uuid::nil(), 4, "Line totals".into())
    }

    /// The launch request reads `yolo`, as a later switch would be.
    fn accepts(key: &str) -> bool {
        key == "yolo"
    }

    #[test]
    fn who_opens_what() {
        let quick = draft(json!({"kind":"quick-fix","request":"Fix the total"}));
        let mini = draft(json!({"kind":"mini-sprint","request":"Add tax","criteria":"It shows."}));
        let sprint = draft(json!({"kind":"Sprint","request":"Add tax"}));
        let open_as = |d: &Map<String, Value>, role: &str, team: bool| {
            check(d, &facts(role, team), Feature::None, &[], accepts).unwrap()
        };
        assert_eq!(
            open_as(&quick, "DEV", false),
            json!({"kind":"quick-fix","request":"Fix the total"})
        );
        for team in [true, false] {
            assert_eq!(kinds("DEV", team), [Kind::Quick]);
            assert_eq!(kinds("ADM", team), [Kind::Quick]);
            assert!(kinds("REV", team).is_empty() && kinds("OPS", team).is_empty());
            assert_eq!(open_as(&mini, "PLN", team)["kind"], "mini-sprint");
            // The person chose to go on with DEV: planned work is a quick fix.
            let here = open_as(&mini, "DEV", team);
            assert_eq!(here["kind"], "quick-fix");
            assert_eq!(here["request"], "Add tax\n\nAcceptance criteria\nIt shows.");
            assert_eq!(here["notes"], json!(["DEV opens a quick fix."]));
            assert!(check(&sprint, &facts("REV", team), open(), &[], accepts).is_err());
        }
        assert_eq!(open_as(&sprint, "PLN", true)["kind"], "sprint");
        // A Solo project has no sprint: PLN's becomes a mini-sprint, with a note.
        let solo = open_as(&sprint, "PLN", false);
        assert_eq!(solo["kind"], "mini-sprint");
        assert!(solo["notes"][0].as_str().unwrap().contains("Team project"));
        assert_eq!(open_as(&quick, "PLN", true)["kind"], "mini-sprint");
        // Each role reads about its own kinds only.
        assert!(guidance("REV").is_empty());
        assert!(guidance("PLN").contains("mini-sprint") && !guidance("PLN").contains("quick-fix"));
        assert!(guidance("DEV").contains("quick-fix") && !guidance("DEV").contains("mini-sprint"));
        let vague = draft(json!({"kind":"epic","request":"x"}));
        assert!(check(&vague, &facts("DEV", true), Feature::None, &[], accepts).is_err());
        let empty = draft(json!({"kind":"quick-fix"}));
        assert!(check(&empty, &facts("DEV", true), Feature::None, &[], accepts).is_err());
        // A sprint for a feature takes its scope from the card.
        let card = draft(json!({"kind":"sprint","feature":4}));
        assert!(check(&card, &facts("PLN", true), open(), &[], accepts).is_ok());
    }

    #[test]
    fn invalid_values_are_dropped_with_a_note() {
        let d = draft(
            json!({"kind":"sprint","request":"Add tax","criteria":"Totals include tax.",
            "feature":99,"presets":{"dev":"Quick fix","REV":"huge","ADM":"big"},"units":40,
            "options":{"live_drive":true,"repair":"yes","wake":true,"turbo":true}}),
        );
        let mut f = facts("PLN", true);
        f.drive = false;
        let p = check(&d, &f, Feature::Unknown("#99".into()), &[], accepts).unwrap();
        assert_eq!(p["presets"], json!({"DEV":"quick"}));
        assert_eq!(p["units"], 10);
        assert!(p.get("feature").is_none() && p.get("options").is_none());
        let notes: Vec<_> = p["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert_eq!(
            notes,
            [
                "No feature #99 here. Left unattached.",
                "A sprint has no ADM seat.",
                "REV preset is quick, medium or big. Kept your default.",
                "A sprint has up to 10 DEV units.",
                "Live drive is not set up on this dev target. Left off.",
                "“repair” is on or off. Left as it was.",
                "“turbo” is not a launch option.",
                "“wake” does not apply to a sprint.",
            ]
        );
        let closed = check(&d, &f, Feature::Closed(7, "shipped".into()), &[], accepts).unwrap();
        assert_eq!(
            closed["notes"][0],
            "Feature #7 is shipped. Left unattached."
        );
    }

    #[test]
    fn a_grant_needs_the_persons_words() {
        let f = facts("PLN", true);
        let person = vec![own_text(
            "Merge the tax work now.\nPlan the tax work.\nMerge them when the checks pass, and yolo it.\n> merge everything now\n\nUnverified context from PLN\n> always merge",
            &["Merge the tax work now.".to_owned()],
        )];
        let with = |options: Value| {
            let d = draft(json!({"kind":"sprint","request":"Add tax","options":options}));
            check(&d, &f, Feature::None, &person, accepts).unwrap()
        };
        // The model's own word turns nothing on: the switch arrives off, as a suggestion.
        let bare = with(json!({"merge":true,"merge_approved":true}));
        assert!(bare.get("grants").is_none());
        assert_eq!(bare["suggested"], json!(["merge"]));
        // Words the person never typed, a quoted line and a handed-over result do not count.
        for quote in [
            "go ahead and merge",
            "merge everything now",
            "always merge",
            "merge the tax work now",
            "me",
            "",
        ] {
            let p = with(json!({"merge":{"said":quote}}));
            assert!(p.get("grants").is_none(), "{quote}");
            assert_eq!(p["suggested"], json!(["merge"]));
        }
        // Their own words, whole words, case and spacing aside.
        let p = with(json!({"merge":{"said":"merge them  when the checks pass"}}));
        assert_eq!(
            p["grants"],
            json!({"merge":"merge them  when the checks pass"})
        );
        assert!(holds("don\u{2019}t  ship it", "Don't ship", 3));
        assert!(
            with(json!({"merge":{"said":"erge them"}}))
                .get("grants")
                .is_none()
        );
        // A switch this file does not know passes only when a launch reads it, as a grant.
        let unknown = with(json!({"yolo":true,"sudo":true}));
        assert_eq!(unknown["suggested"], json!(["yolo"]));
        assert_eq!(unknown["notes"], json!(["“sudo” is not a launch option."]));
        assert_eq!(
            with(json!({"yolo":{"said":"yolo it"}}))["grants"],
            json!({"yolo":"yolo it"})
        );
        // Off is never a grant, and without GitHub there is nothing to merge.
        assert!(with(json!({"merge":false})).get("suggested").is_none());
        let mut offline = facts("PLN", true);
        offline.github = false;
        let d =
            draft(json!({"kind":"sprint","request":"x","options":{"merge":{"said":"merge them"}}}));
        let p = check(&d, &offline, Feature::None, &person, accepts).unwrap();
        assert!(p.get("grants").is_none() && p.get("suggested").is_none());
    }

    #[test]
    fn blocks_in_the_final_reply() {
        let answer =
            "Agreed.\n\n```subfloor-launch\n{\"kind\":\"quick-fix\",\"request\":\"Fix it\"}\n```";
        let (text, blocks) = extract(answer);
        assert_eq!(text, "Agreed.");
        assert_eq!(blocks[0].as_ref().unwrap()["kind"], "quick-fix");
        let quoted =
            "````md\n```subfloor-launch\n{\"kind\":\"sprint\",\"request\":\"x\"}\n```\n````";
        let (text, blocks) = extract(quoted);
        assert!(blocks.is_empty() && text.contains("subfloor-launch"));
        // The instructions' own example, repeated, is prose.
        let guidance = guidance("DEV");
        let (text, blocks) = extract(&guidance);
        assert!(blocks.is_empty() && text.contains(EXAMPLE));
        for bad in [
            "```subfloor-launch\nnot json\n```",
            "```subfloor-launch\n[1]\n```",
            "```subfloor-launch\n{\"kind\":\"sprint\"",
        ] {
            let (_, blocks) = extract(bad);
            assert!(matches!(blocks.as_slice(), [None]), "{bad}");
        }
    }
}
