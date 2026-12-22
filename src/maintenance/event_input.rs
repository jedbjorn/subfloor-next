//! A delivery is only a hint. Preserve no event prose or URLs and never
//! use an unsigned header to choose the project, item or permitted action.
mod envelope;

use crate::{App, github::broker::valid_repository};
use envelope::Envelope;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{os::unix::fs::MetadataExt, path::Path};
use uuid::Uuid;

pub(super) use envelope::MAX_ENVELOPE;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub(super) installation_id: i64,
    secret: String,
    #[serde(skip)]
    pub(super) pin: Vec<u8>,
}

pub(super) fn profile(app: &App) -> Result<Profile, &'static str> {
    let path = std::env::var_os("SF_GITHUB_EVENTS_CONFIG").ok_or("unconfigured")?;
    let access = app.access.read().map_err(|_| "invalid")?;
    let managed = app.cfg.tailnet_host.is_some();
    let pairing = (!managed && access.host.is_some()).then(|| app.cfg.state.join("serve.json"));
    // Pin both the owner and any host defaults used by review.
    let settings = serde_json::to_vec(&(&*access, managed, &app.cfg.model, &app.cfg.effort))
        .map_err(|_| "invalid")?;
    Profile::open(
        Path::new(&path),
        &app.cfg.state,
        pairing.as_deref(),
        &settings,
    )
    .ok_or("invalid")
}

impl Profile {
    fn open(path: &Path, state: &Path, pairing: Option<&Path>, settings: &[u8]) -> Option<Self> {
        if !path.is_absolute() || path.starts_with(state.join("worktrees")) {
            return None;
        }
        // Check for both normal checkouts and linked worktrees without
        // invoking Git or reading repository configuration.
        for parent in path.parent()?.ancestors() {
            let marker = parent.join(".git");
            match marker.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                // A shared sticky temp root may have an empty sandbox
                // mount at /tmp/.git. Keep checking every private ancestor.
                Ok(meta)
                    if parent == Path::new("/tmp")
                        && parent.metadata().ok()?.mode() & 0o1000 != 0
                        && meta.is_dir()
                        && marker.read_dir().ok()?.next().is_none() => {}
                _ => return None,
            }
        }
        let (mut profile, pin) = super::private_file::read::<Self>(path, pairing)?;
        if profile.installation_id <= 0
            || !(32..=256).contains(&profile.secret.len())
            || !profile.secret.bytes().all(|c| c.is_ascii_graphic())
        {
            return None;
        }
        profile.pin = Sha256::new()
            .chain_update(pin)
            .chain_update(settings)
            .chain_update(path.as_os_str().as_encoded_bytes())
            .finalize()
            .to_vec();
        Some(profile)
    }

    /// The delivery ID and exact body of an envelope signed with the host
    /// secret, and its event name. Nothing in the body is read before this.
    fn authentic(&self, bytes: &[u8]) -> Option<(Envelope, Uuid, Vec<u8>)> {
        let packet = Envelope::parse(bytes)?;
        let (delivery, body) = packet.decode()?;
        let hex = packet.signature.strip_prefix("sha256=")?;
        let mut signature = [0; 32];
        let (pairs, _) = hex.as_bytes().as_chunks::<2>();
        for (byte, pair) in signature.iter_mut().zip(pairs) {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }

        // GitHub signs the original bytes, including whitespace. Do not
        // deserialize any event field before the standard MAC check.
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.as_bytes()).ok()?;
        mac.update(&body);
        mac.verify_slice(&signature).ok()?;
        Some((packet, delivery, body))
    }

    /// A signed check run, check suite, status or pull request delivery from
    /// this installation, reduced to the repository, PR numbers and head
    /// commits it names. Only ever a reason to read sooner.
    pub(super) fn hint(&self, bytes: &[u8]) -> Option<Hint> {
        let (packet, delivery, body) = self.authentic(bytes)?;
        let payload = serde_json::from_str::<Object<HintPayload>>(std::str::from_utf8(&body).ok()?)
            .ok()?
            .fields;
        let repo = payload.repository;
        if payload.installation.id != self.installation_id
            || repo.id <= 0
            || !valid_repository(&repo.full_name)
        {
            return None;
        }
        let (numbers, heads): (Vec<i32>, Vec<String>) = match packet.event.as_str() {
            "check_run" | "check_suite" => {
                let suite = if packet.event == "check_run" {
                    payload.check_run
                } else {
                    payload.check_suite
                }?
                .fields;
                let numbers = suite.pull_requests.into_iter().map(|p| p.fields.number);
                (numbers.collect(), vec![suite.head_sha])
            }
            "status" => (vec![], vec![payload.sha?]),
            "pull_request" => {
                let pr = payload.pull_request?.fields;
                if payload.number != Some(pr.number) {
                    return None;
                }
                (vec![pr.number], vec![pr.head.sha])
            }
            _ => return None,
        };
        let heads: Vec<String> = heads
            .into_iter()
            .filter(|h| h.len() == 40 && h.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
            .collect();
        let numbers: Vec<i32> = numbers.into_iter().filter(|n| *n > 0).take(16).collect();
        if numbers.is_empty() && heads.is_empty() {
            return None;
        }
        Some(Hint {
            delivery,
            digest: Sha256::digest(&body).to_vec(),
            repository: repo.full_name,
            numbers,
            heads,
        })
    }

    pub(super) fn verify(&self, bytes: &[u8]) -> Option<Event> {
        let (packet, delivery, body) = self.authentic(bytes)?;

        let payload = serde_json::from_str::<Object<Payload>>(std::str::from_utf8(&body).ok()?)
            .ok()?
            .fields;
        let repo = payload.repository;
        if payload.installation.id != self.installation_id
            || repo.id <= 0
            || !valid_repository(&repo.full_name)
        {
            return None;
        }
        let (kind, item, path) = match (payload.alert, payload.pull_request, payload.number) {
            (Some(Object { fields: alert }), None, None)
                if packet.event == "dependabot_alert"
                    && matches!(payload.action.as_str(), "created" | "reopened") =>
            {
                (Kind::Alert, alert, "dependabot/alerts")
            }
            (None, Some(pr), Some(number))
                if packet.event == "pull_request"
                    && matches!(
                        payload.action.as_str(),
                        "opened" | "reopened" | "synchronize"
                    )
                    && number == pr.item.number
                    && pr.id > 0
                    && pr.user.id == 49699333
                    && pr.user.login == "dependabot[bot]"
                    && pr.user.r#type == "Bot"
                    && pr.base.repo == repo
                    && pr.head.repo == repo
                    && pr.head.sha.len() == 40
                    && pr.head.sha.bytes().all(|c| c.is_ascii_hexdigit()) =>
            {
                (
                    Kind::Pull {
                        id: pr.id,
                        head: pr.head.sha,
                    },
                    pr.item,
                    "pulls",
                )
            }
            _ => return None,
        };
        let expected = format!(
            "https://api.github.com/repos/{}/{path}/{}",
            repo.full_name, item.number
        );
        if item.number <= 0
            || item.state != "open"
            || !item.url.eq_ignore_ascii_case(&expected)
            || !utc(&item.updated_at)
        {
            return None;
        }
        Some(Event {
            delivery,
            digest: Sha256::digest(&body).to_vec(),
            installation_id: payload.installation.id,
            repository: repo.full_name,
            repository_id: repo.id,
            kind,
            number: item.number,
            updated_at: item.updated_at,
        })
    }
}

pub(super) struct Event {
    pub(super) delivery: Uuid,
    pub(super) digest: Vec<u8>,
    pub(super) installation_id: i64,
    pub(super) repository: String,
    pub(super) repository_id: i64,
    pub(super) kind: Kind,
    pub(super) number: i32,
    pub(super) updated_at: String,
}

pub(super) enum Kind {
    Alert,
    Pull { id: i64, head: String },
}

pub(super) struct Hint {
    pub(super) delivery: Uuid,
    pub(super) digest: Vec<u8>,
    pub(super) repository: String,
    pub(super) numbers: Vec<i32>,
    pub(super) heads: Vec<String>,
}

#[derive(Deserialize)]
struct HintPayload {
    #[serde(deserialize_with = "object")]
    repository: Repository,
    #[serde(deserialize_with = "object")]
    installation: Installation,
    check_run: Option<Object<Suite>>,
    check_suite: Option<Object<Suite>>,
    pull_request: Option<Object<HintPull>>,
    number: Option<i32>,
    sha: Option<String>,
}

#[derive(Deserialize)]
struct Suite {
    head_sha: String,
    #[serde(default)]
    pull_requests: Vec<Object<Number>>,
}

#[derive(Deserialize)]
struct Number {
    number: i32,
}

#[derive(Deserialize)]
struct HintPull {
    number: i32,
    #[serde(deserialize_with = "object")]
    head: Sha,
}

#[derive(Deserialize)]
struct Sha {
    sha: String,
}

// Flatten requires a JSON object. Ordinary Serde structs also accept an
// array in field order. Keep duplicate-key detection for all used fields.
#[derive(Deserialize)]
struct Object<T> {
    #[serde(flatten)]
    fields: T,
}

fn object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Object::deserialize(d)?.fields)
}

#[derive(Deserialize)]
struct Payload {
    action: String,
    #[serde(deserialize_with = "object")]
    repository: Repository,
    #[serde(deserialize_with = "object")]
    installation: Installation,
    alert: Option<Object<Item>>,
    pull_request: Option<Pull>,
    number: Option<i32>,
}

#[derive(Deserialize)]
struct Installation {
    id: i64,
}

#[derive(Deserialize, PartialEq)]
struct Repository {
    id: i64,
    full_name: String,
}

#[derive(Deserialize)]
struct Item {
    number: i32,
    state: String,
    url: String,
    updated_at: String,
}

#[derive(Deserialize)]
struct Pull {
    id: i64,
    #[serde(flatten)]
    item: Item,
    #[serde(deserialize_with = "object")]
    user: Author,
    #[serde(deserialize_with = "object")]
    head: Head,
    #[serde(deserialize_with = "object")]
    base: Base,
}

#[derive(Deserialize)]
struct Author {
    id: i64,
    login: String,
    r#type: String,
}

#[derive(Deserialize)]
struct Head {
    #[serde(deserialize_with = "object")]
    repo: Repository,
    sha: String,
}

#[derive(Deserialize)]
struct Base {
    #[serde(deserialize_with = "object")]
    repo: Repository,
}

// Exact UTC seconds only. Reject invalid calendar values before PostgreSQL
// compares this timestamp to the activation and freshness windows.
fn utc(s: &str) -> bool {
    const FORMAT: &[u8] = b"0000-00-00T00:00:00Z";
    if s.len() != FORMAT.len()
        || !s.bytes().zip(FORMAT).all(|(c, &f)| {
            if f == b'0' {
                c.is_ascii_digit()
            } else {
                c == f
            }
        })
    {
        return false;
    }
    let digits = |part: &str| part.parse::<u32>().unwrap_or_default();
    let year = digits(&s[..4]);
    let days = match digits(&s[5..7]) {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    year > 0
        && (1..=days).contains(&digits(&s[8..10]))
        && digits(&s[11..13]) < 24
        && digits(&s[14..16]) < 60
        && digits(&s[17..19]) < 60
}

#[cfg(test)]
mod tests;
