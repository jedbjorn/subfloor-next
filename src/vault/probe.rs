//! The Test action: the daemon checks one stored key itself with one small
//! GET (8 s, no redirects, no proxy). Only the outcome is kept: `ok` for 2xx,
//! `rejected` for 401/403, `unreachable` for anything else, `unsupported`
//! for kinds without a probe. A search client may name one more status that
//! means a refused key (Brave's 422). Provider text is never read, stored or
//! logged.
use super::{
    Target, Vault,
    providers::{self, Auth, Provider},
    proxy,
    store::{Failure, Refused},
};
use crate::research::net;
use axum::http::header;
use serde_json::Value;
use std::{collections::HashMap, sync::OnceLock, time::Duration};
use uuid::Uuid;

const TIMEOUT: Duration = Duration::from_secs(8);

fn client(public: bool) -> Option<&'static reqwest::Client> {
    static CLIENTS: [OnceLock<Option<reqwest::Client>>; 2] = [OnceLock::new(), OnceLock::new()];
    CLIENTS[usize::from(public)]
        .get_or_init(|| proxy::builder(public).timeout(TIMEOUT).build().ok())
        .as_ref()
}

fn origins() -> &'static HashMap<&'static str, String> {
    static ORIGINS: OnceLock<HashMap<&'static str, String>> = OnceLock::new();
    ORIGINS.get_or_init(providers::test_origins)
}

/// The probe URL for an entry, or None when its base may not be used.
fn url(p: &Provider, probe: &str, t: &Target, daemon_port: u16) -> Option<String> {
    let origin = origins().get(p.kind).map(String::as_str);
    match &p.ai {
        Some(ai) => {
            let base = if p.kind == "openai-compatible" {
                t.base_url
                    .clone()
                    .filter(|b| !t.member || net::policy().provider(b))?
            } else {
                providers::rebase(ai.upstream, origin)
            };
            proxy::safe_base(&base, daemon_port)
                .then(|| format!("{}{probe}", base.trim_end_matches('/')))
        }
        None => {
            let url = providers::rebase(probe, origin);
            // A fixed query from the table (Brave's one-result search) is
            // kept; the base before it gets the usual check.
            let base = url.split_once('?').map_or(url.as_str(), |(base, _)| base);
            proxy::safe_base(base, daemon_port).then(|| url.clone())
        }
    }
}

pub(super) fn outcome(status: Option<reqwest::StatusCode>) -> &'static str {
    match status {
        Some(s) if s.is_success() => "ok",
        Some(s) if s.as_u16() == 401 || s.as_u16() == 403 => "rejected",
        _ => "unreachable",
    }
}

/// `outcome`, plus the kind's own key-refused statuses.
fn kind_outcome(p: &Provider, status: Option<reqwest::StatusCode>) -> &'static str {
    let refused = p
        .search
        .as_ref()
        .zip(status)
        .is_some_and(|(s, status)| s.rejects.contains(&status.as_u16()));
    if refused { "rejected" } else { outcome(status) }
}

/// The header that carries the key: the AI wiring, else the search client's.
fn probe_auth(p: &Provider) -> Auth {
    match (&p.ai, &p.search) {
        (Some(ai), _) => ai.upstream_auth,
        (None, Some(search)) => search.auth,
        (None, None) => Auth::Bearer,
    }
}

async fn check(url: &str, p: &Provider, t: &Target) -> &'static str {
    let auth = probe_auth(p);
    let (Some(client), Some((name, value))) = (
        client(t.member && p.kind == "openai-compatible"),
        proxy::credential(auth, t.value.expose()),
    ) else {
        return "unreachable";
    };
    let mut req = client
        .get(url)
        .header(name, value)
        .header(header::USER_AGENT, proxy::AGENT)
        .header(header::ACCEPT, "application/json");
    if p.kind == "anthropic" {
        req = req.header("anthropic-version", "2023-06-01");
    }
    // The body is never read; dropping the response closes it.
    kind_outcome(p, req.send().await.ok().map(|r| r.status()))
}

/// Probe one entry and store the result for that value version. Returns the
/// status and the stored `checked_at`.
pub(super) async fn test(
    v: &Vault,
    id: Uuid,
    remote: bool,
) -> Result<(&'static str, Value), Failure> {
    let scope = v.scope(id).await?.ok_or(Refused::Missing)?;
    let p = providers::find(&scope.kind).ok_or(Refused::Missing)?;
    let (version, base_url, status) = match p.probe {
        None => {
            let (version, base_url): (i32, Option<String>) =
                sqlx::query_as("SELECT version, base_url FROM vault_entries WHERE id=$1")
                    .bind(id)
                    .fetch_optional(&v.db)
                    .await?
                    .ok_or(Refused::Missing)?;
            (version, base_url, "unsupported")
        }
        Some(probe) => {
            let target = v.open_entry(id).await?.ok_or(Refused::Missing)?;
            let status = match url(p, probe, &target, proxy::daemon_port()) {
                Some(url) => check(&url, p, &target).await,
                None => "unreachable",
            };
            (target.version, target.base_url.clone(), status)
        }
    };
    let at = v
        .record_check(id, version, base_url.as_deref(), status, Some(remote))
        .await?
        .ok_or(Refused::Stale)?;
    Ok((status, at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcomes() {
        let s = |n| Some(reqwest::StatusCode::from_u16(n).unwrap());
        assert_eq!(outcome(s(200)), "ok");
        assert_eq!(outcome(s(204)), "ok");
        assert_eq!(outcome(s(401)), "rejected");
        assert_eq!(outcome(s(403)), "rejected");
        for n in [301, 302, 404, 429, 500, 503] {
            assert_eq!(outcome(s(n)), "unreachable", "{n}");
        }
        assert_eq!(outcome(None), "unreachable");
        // Brave refuses an unknown token with 422; for others 422 is not a verdict.
        let find = |k: &str| providers::find(k).unwrap();
        assert_eq!(kind_outcome(find("brave"), s(422)), "rejected");
        assert_eq!(kind_outcome(find("brave"), s(401)), "rejected");
        assert_eq!(kind_outcome(find("brave"), s(429)), "unreachable");
        assert_eq!(kind_outcome(find("brave"), s(200)), "ok");
        assert_eq!(kind_outcome(find("brave"), None), "unreachable");
        assert_eq!(kind_outcome(find("tavily"), s(422)), "unreachable");
        assert_eq!(kind_outcome(find("tavily"), s(401)), "rejected");
        assert_eq!(kind_outcome(find("openai"), s(422)), "unreachable");
    }

    #[test]
    fn probe_headers() {
        let find = |k: &str| providers::find(k).unwrap();
        let name = |k: &str| match probe_auth(find(k)) {
            Auth::Bearer => "authorization",
            Auth::Header(h) => h,
        };
        assert_eq!(name("brave"), "x-subscription-token");
        assert_eq!(name("tavily"), "authorization");
        assert_eq!(name("ollama-cloud"), "authorization");
        assert_eq!(name("anthropic"), "x-api-key");
        assert_eq!(name("github"), "authorization");
        // Header names must be valid lowercase for HeaderName::from_static.
        assert!(proxy::credential(probe_auth(find("brave")), "test-key-1234").is_some());
    }

    #[test]
    fn probe_urls() {
        let t = |base: Option<&str>| Target {
            version: 1,
            base_url: base.map(str::to_owned),
            value: super::super::Secret(zeroize::Zeroizing::new(String::new())),
            member: false,
        };
        let find = |k: &str| providers::find(k).unwrap();
        let probe = |k: &str, base| url(find(k), find(k).probe.unwrap(), &t(base), 39170);
        assert_eq!(
            probe("openai", None).as_deref(),
            Some("https://api.openai.com/v1/models")
        );
        assert_eq!(
            probe("anthropic", None).as_deref(),
            Some("https://api.anthropic.com/v1/models")
        );
        assert_eq!(
            probe("deepseek", None).as_deref(),
            Some("https://api.deepseek.com/models")
        );
        assert_eq!(
            probe("ollama-cloud", None).as_deref(),
            Some("https://ollama.com/v1/models")
        );
        assert_eq!(
            probe("github", None).as_deref(),
            Some("https://api.github.com/user")
        );
        assert_eq!(
            probe("cloudflare", None).as_deref(),
            Some("https://api.cloudflare.com/client/v4/user/tokens/verify")
        );
        assert_eq!(
            probe("brave", None).as_deref(),
            Some("https://api.search.brave.com/res/v1/web/search?q=subfloor&count=1")
        );
        assert_eq!(
            probe("tavily", None).as_deref(),
            Some("https://api.tavily.com/usage")
        );
        assert_eq!(
            probe("openai-compatible", Some("http://127.0.0.1:8080/v1/")).as_deref(),
            Some("http://127.0.0.1:8080/v1/models")
        );
        // Never the daemon's own listener.
        assert_eq!(
            probe("openai-compatible", Some("http://localhost:39170/v1")),
            None
        );
        assert_eq!(probe("openai-compatible", None), None);
    }
}
