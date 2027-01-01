//! Ask Jev, TypeSafe's typed-decision model, about decisions
//! and delivery review (https://docs.typesafe.ai/api). Jev answers with
//! probabilities over options this file lists; it writes nothing and decides
//! nothing. Everything sent passes the same check as text for GitHub first.
use crate::loops::backoff;
use crate::vault::{self, Error, detect, providers, proxy, scrub};
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use std::{sync::OnceLock, time::Duration};
use tokio::time::{Instant, sleep, timeout_at};

/// Pinned: aliases move, and scores of two versions do not compare.
pub(crate) const MODEL: &str = "jev-1.16.0";
const UPSTREAM: &str = "https://api.typesafe.ai/v1/systemone";
pub(super) const KIND: &str = "typesafe";
/// The first pause after "too many requests" or "overloaded"; doubles.
const PAUSE: f64 = 0.3;
/// The whole request. Jev reads 32k tokens for each question; this is under
/// that even at two bytes a token.
pub(crate) const MAX: usize = 48 * 1024;
const MAX_ANSWER: usize = 64 * 1024;

#[derive(Debug)]
pub(crate) enum Unjudged {
    NoKey,
    Rejected,
    Secret,
    Limited,
    Timeout,
    Unavailable,
    /// Jev answered, and the answer is not one.
    Invalid,
    /// The request is over the size limit and was not sent.
    TooLarge,
}

impl Unjudged {
    /// The reason as the log of entries names it.
    pub(super) fn code(&self) -> &'static str {
        match self {
            Unjudged::NoKey => "no_key",
            Unjudged::Rejected => "rejected",
            Unjudged::Secret => "secret",
            Unjudged::Limited => "limited",
            Unjudged::Timeout => "timeout",
            Unjudged::Unavailable => "unavailable",
            Unjudged::Invalid => "invalid",
            Unjudged::TooLarge => "too_large",
        }
    }
}

impl std::fmt::Display for Unjudged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Unjudged {}

pub(crate) fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.len() <= max {
        text.to_owned()
    } else {
        format!("{}…", &text[..text.floor_char_boundary(max)])
    }
}

/// Every text in the request, as it reads before JSON escapes it.
fn texts(value: &Value, out: &mut String) {
    match value {
        Value::String(s) => {
            out.push_str(s);
            out.push('\n');
        }
        Value::Array(items) => items.iter().for_each(|v| texts(v, out)),
        Value::Object(map) => map.values().for_each(|v| texts(v, out)),
        _ => {}
    }
}

/// Whether the request holds a vault value or a real key.
pub(super) fn holds_secret(needles: &scrub::Needles, request: &Value, body: &str) -> bool {
    let mut plain = String::new();
    texts(request, &mut plain);
    [plain.as_str(), body]
        .iter()
        .any(|text| !detect::boundary(needles, text, "").is_empty())
}

fn chance(value: &Value) -> Option<f64> {
    value.as_f64().filter(|p| (0.0..=1.0).contains(p))
}

fn client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .referer(false)
                .user_agent(concat!("Subfloor/", env!("CARGO_PKG_VERSION")))
                .build()
                .ok()
        })
        .as_ref()
}

fn endpoint() -> &'static str {
    static URL: OnceLock<String> = OnceLock::new();
    URL.get_or_init(|| {
        let origins = providers::test_origins();
        providers::rebase(UPSTREAM, origins.get(KIND).map(String::as_str))
    })
}

async fn send(request: &Value, wait: Duration) -> Result<Value, Unjudged> {
    let until = Instant::now() + wait;
    let mut limited = false;
    timeout_at(until, ask(request, until, &mut limited))
        .await
        .unwrap_or(Err(if limited {
            Unjudged::Limited
        } else {
            Unjudged::Timeout
        }))
}

async fn ask(request: &Value, until: Instant, limited: &mut bool) -> Result<Value, Unjudged> {
    let body = request.to_string();
    if body.len() > MAX {
        return Err(Unjudged::Unavailable);
    }
    // A locked vault is not an empty one: what it holds is then unknown.
    let needles = scrub::complete().await.map_err(|_| Unjudged::NoKey)?;
    if holds_secret(&needles, request, &body) {
        return Err(Unjudged::Secret);
    }
    let vault = vault::get().ok_or(Unjudged::NoKey)?;
    let key = match vault.resolve(crate::auth::LOCAL, KIND, None, None).await {
        Ok(Some(key)) => key,
        Ok(None) | Err(Error::NoValue | Error::Locked(_) | Error::KeyFile) => {
            return Err(Unjudged::NoKey);
        }
        Err(_) => return Err(Unjudged::Unavailable),
    };
    let (name, value) = proxy::credential(providers::Auth::Bearer, key.value.expose())
        .ok_or(Unjudged::Unavailable)?;
    let client = client().ok_or(Unjudged::Unavailable)?;
    let _ = vault.touch(key.id).await;
    let mut refused = 0;
    loop {
        let response = client
            .post(endpoint())
            .header(name.clone(), value.clone())
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.clone())
            .send()
            .await
            .map_err(|_| Unjudged::Unavailable)?;
        match response.status() {
            StatusCode::OK => return read(response).await,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                let _ = vault
                    .record_check(
                        key.id,
                        key.version,
                        key.base_url.as_deref(),
                        "rejected",
                        None,
                    )
                    .await;
                return Err(Unjudged::Rejected);
            }
            status if status.as_u16() == 429 || status.as_u16() == 529 => {
                *limited = true;
                let asked = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok()?.trim().parse().ok())
                    .map(Duration::from_secs);
                refused += 1;
                let pause = backoff(refused, PAUSE, 60.0, None).unwrap_or(PAUSE);
                let pause = Duration::from_secs_f64(pause);
                let wait = asked.unwrap_or(pause).max(pause);
                if wait >= until.saturating_duration_since(Instant::now()) {
                    return Err(Unjudged::Limited);
                }
                sleep(wait).await;
            }
            _ => return Err(Unjudged::Unavailable),
        }
    }
}

async fn read(mut response: reqwest::Response) -> Result<Value, Unjudged> {
    let mut body = Vec::new();
    while let Some(part) = response.chunk().await.map_err(|_| Unjudged::Unavailable)? {
        if body.len() + part.len() > MAX_ANSWER {
            return Err(Unjudged::Unavailable);
        }
        body.extend_from_slice(&part);
    }
    serde_json::from_slice(&body).map_err(|_| Unjudged::Invalid)
}

/// How long one request about an entry may take, retries included.
const ENTRY_WAIT: Duration = Duration::from_secs(20);

/// The probability of yes for each yes-or-no question of one request about
/// an entry. A request over the size limit or with a secret is not sent.
pub(super) async fn yes_or_no(request: &Value) -> Result<super::lines::Scores, Unjudged> {
    if !fits(request) {
        return Err(Unjudged::TooLarge);
    }
    let reply = send(request, ENTRY_WAIT).await?;
    let asked = request["questions"].as_object().ok_or(Unjudged::Invalid)?;
    asked
        .keys()
        .map(|name| Some((name.clone(), chance(&reply["answers"][name]["noul"])?)))
        .collect::<Option<_>>()
        .ok_or(Unjudged::Invalid)
}

fn probabilities<'a>(
    offered: &serde_json::Map<String, Value>,
    answer: &'a Value,
) -> Option<&'a serde_json::Map<String, Value>> {
    let options = answer["probabilities"].as_object()?;
    let mut total = 0.;
    for (name, value) in options {
        offered.get(name)?;
        total += chance(value)?;
    }
    ((total - 1.).abs() <= 0.01).then_some(options)
}

/// Each review stage has minutes for paging. A slow page holds just
/// one slot for up to twenty seconds, including retries.
pub(crate) const REVIEW_WAIT: Duration = Duration::from_secs(180);

/// Screen complete evidence before splitting it, including secrets which
/// would straddle two requests. Each send still checks its own request.
pub(crate) async fn screen(value: &Value) -> Result<(), Unjudged> {
    let needles = scrub::complete().await.map_err(|_| Unjudged::NoKey)?;
    if holds_secret(&needles, value, &value.to_string()) {
        return Err(Unjudged::Secret);
    }
    Ok(())
}

fn split(value: Value) -> (Value, Value) {
    let text = if let Value::String(s) = value {
        s
    } else {
        value.to_string()
    };
    let (a, b) = text.split_at(text.floor_char_boundary(text.len() / 2));
    (json!(a), json!(b))
}

pub(crate) fn fits(request: &Value) -> bool {
    request.to_string().len() <= MAX
}

/// Keep lists of choices intact at item boundaries. Long evidence
/// and findings can also span pages, after screening the whole text.
pub(crate) fn pages(
    subject: &Value,
    data: &Value,
    build: impl Fn(&Value, &Value) -> Value,
) -> Vec<Value> {
    let mut pages = Vec::new();
    let mut pending = vec![(subject.clone(), data.clone())];
    while let Some((subject, data)) = pending.pop() {
        let request = build(&subject, &data);
        if fits(&request) {
            pages.push(request);
        } else if let Some(items) = data.as_array().filter(|a| a.len() > 1) {
            let (left, right) = items.split_at(items.len() / 2);
            pending.push((subject.clone(), json!(right)));
            pending.push((subject, json!(left)));
        } else if subject.to_string().len() > data.to_string().len() {
            let (left, right) = split(subject);
            pending.push((right, data.clone()));
            pending.push((left, data));
        } else if !data.is_array() {
            let (left, right) = split(data);
            pending.push((subject.clone(), right));
            pending.push((subject, left));
        }
    }
    pages
}

/// Keep completed pages in input order even if another page fails or
/// the stage runs out of time. Dropping the stream cancels pending calls.
pub(crate) async fn review<T>(requests: Vec<(T, Value)>, until: Instant) -> Vec<(T, Value, Value)> {
    use futures_util::{StreamExt, stream};
    let mut calls = stream::iter(requests.into_iter().enumerate())
        .map(|(i, (tag, mut request))| async move {
            let answer = choices(&request).await.ok()?;
            Some((i, (tag, request["state"].take(), answer)))
        })
        .buffer_unordered(4);
    let mut done = Vec::new();
    while let Ok(Some(page)) = timeout_at(until, calls.next()).await {
        if let Some(page) = page {
            done.push(page);
        }
    }
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, result)| result).collect()
}

/// Only the probabilities of listed choices may come back into a prompt.
async fn choices(request: &Value) -> Result<Value, Unjudged> {
    let reply = send(request, Duration::from_secs(20)).await?;
    let mut scores = json!({});
    for (name, q) in request["questions"]
        .as_object()
        .ok_or(Unjudged::Unavailable)?
    {
        let offered = q["criteria"].as_object().ok_or(Unjudged::Unavailable)?;
        let p = probabilities(offered, &reply["answers"][name]).ok_or(Unjudged::Unavailable)?;
        scores[name] = Value::Object(p.clone());
    }
    Ok(scores)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_anywhere_stops_the_send() {
        let value = ["quote\"d", "-vault-value"].concat();
        let tag = scrub::Tag {
            entry: uuid::Uuid::nil(),
            previous: false,
        };
        let needles = scrub::Needles::tagged([(value.as_str(), Some(tag))]);
        let sent = json!({"model": MODEL, "questions": {"captures": {"type": "noul"}},
            "state": {"line": "Store all reports locally.", "context": {"said": ["Please store them locally."]},
                "entries": [{"line": "Prices in euros."}]}});
        assert!(!holds_secret(&needles, &sent, &sent.to_string()));
        for path in ["/state/line", "/state/context/said/0", "/state/entries/0/line"] {
            let mut secret = sent.clone();
            *secret.pointer_mut(path).unwrap() = json!(value);
            assert!(holds_secret(&needles, &secret, &secret.to_string()));
        }
    }
}
