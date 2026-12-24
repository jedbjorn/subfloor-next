//! Where a person makes, replaces and deletes a key of each kind: the one
//! table behind every such link in the app. Each address is named in the
//! provider's own documentation (the page above it); one that could not be
//! confirmed there is left out, never guessed. The app only shows these
//! links. Nothing opens them for the person.
use super::providers;
use serde_json::{Value, json};

const KEY_PAGES: &[(&str, &str)] = &[
    // https://help.openai.com/en/articles/4936850-where-do-i-find-my-openai-api-key
    ("openai", "https://platform.openai.com/api-keys"),
    // https://platform.claude.com/docs/en/get-api-key
    ("anthropic", "https://platform.claude.com/keys/api-keys"),
    // https://api-docs.deepseek.com/
    ("deepseek", "https://platform.deepseek.com/api_keys"),
    // https://docs.ollama.com/api/authentication
    ("ollama-cloud", "https://ollama.com/settings/keys"),
    // https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens
    // Its parameters choose the permissions the app's own calls need
    // (`github::broker`, and the push): code, releases and tags, pull requests,
    // commit statuses, Dependabot alerts, the log of a failed check, and
    // commits that change workflows. These tokens cannot read check runs.
    (
        "github",
        "https://github.com/settings/personal-access-tokens/new?actions=read&\
         contents=write&\
         pull_requests=write&\
         statuses=read&\
         vulnerability_alerts=read&\
         workflows=write",
    ),
    // https://api-dashboard.search.brave.com/documentation/quickstart
    ("brave", "https://api-dashboard.search.brave.com/app/keys"),
    // https://help.tavily.com/articles/9170796666-how-can-i-create-an-api-key
    ("tavily", "https://app.tavily.com/home"),
    // https://docs.typesafe.ai/introduction/quickstart
    ("typesafe", "https://console.typesafe.ai/keys"),
    // https://developers.cloudflare.com/fundamentals/api/get-started/create-token/
    (
        "cloudflare",
        "https://dash.cloudflare.com/?to=/:account/settings/profile/api-tokens",
    ),
];

/// `{at, url}`: the provider's short name and its key page. Null for a kind
/// without one, such as an endpoint of the person's own.
pub(crate) fn key_page(kind: &str) -> Value {
    let url = KEY_PAGES.iter().find(|(k, _)| *k == kind).map(|(_, u)| u);
    match (url, providers::find(kind)) {
        (Some(url), Some(p)) => {
            json!({"at": p.label.split(" (").next(), "url": url})
        }
        _ => Value::Null,
    }
}

/// The key pages of the AI providers OpenCode can use.
pub(crate) fn ai() -> Vec<Value> {
    providers::PROVIDERS
        .iter()
        .filter(|p| p.ai.is_some())
        .map(|p| key_page(p.kind))
        .filter(|page| !page.is_null())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kinds that have no key page on purpose: an endpoint of the person's
    /// own, and values from anywhere.
    const WITHOUT: &[&str] = &["openai-compatible", "custom"];

    #[test]
    fn every_kind_has_a_key_page_or_is_listed_without() {
        for p in providers::PROVIDERS {
            assert_eq!(
                key_page(p.kind).is_null(),
                WITHOUT.contains(&p.kind),
                "{}: add its key page to KEY_PAGES, or list it in WITHOUT",
                p.kind
            );
        }
        let guide = include_str!("../../docs/workspace.md");
        for (kind, url) in KEY_PAGES {
            assert!(providers::find(kind).is_some(), "{kind}");
            assert!(url.starts_with("https://"), "{url}");
            // DevOps and ADM read the links in the guide.
            assert!(guide.contains(&format!("]({url})")), "{url}");
        }
        assert_eq!(key_page("typesafe")["at"], "TypeSafe");
        assert_eq!(ai().len(), 4);
    }
}
