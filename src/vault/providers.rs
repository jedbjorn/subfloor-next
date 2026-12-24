//! Static per-kind table read by the key proxy, the Test probe and the
//! OpenCode and GitHub consumers. Routes follow the S0 observations of
//! OpenCode 2.6.3: OpenCode appends the request path to the configured
//! baseURL `http://<proxy>/<id>`, one POST path per kind.
// Package and consumer fields are read by the OpenCode cutover slice.
#![allow(dead_code)]
use serde::Serialize;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Scope {
    Global,
    Project,
    Both,
}

impl Scope {
    pub(crate) fn allows(self, project: bool) -> bool {
        match self {
            Scope::Global => !project,
            Scope::Project => project,
            Scope::Both => true,
        }
    }
}

/// Value rules: integrated values are API tokens; stash values are any short text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// 8 to 8192 bytes of printable ASCII without spaces.
    Token,
    /// Printable UTF-8 up to 16 KiB; newlines and tabs allowed.
    Text,
}

impl Rule {
    /// Messages never echo the value.
    pub(crate) fn check(self, value: &str) -> Result<(), &'static str> {
        let ok = match self {
            Rule::Token => {
                (8..=8192).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
            }
            Rule::Text => {
                !value.trim().is_empty()
                    && value.len() <= 16 * 1024
                    && value
                        .chars()
                        .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
            }
        };
        ok.then_some(()).ok_or(match self {
            Rule::Token => "Paste only the token: 8 to 8192 printable characters, no spaces.",
            Rule::Text => "Enter up to 16 KiB of printable text.",
        })
    }
}

/// How a later consumer authenticates against the upstream API.
#[derive(Clone, Copy)]
pub(crate) enum Auth {
    Bearer,
    Header(&'static str),
}

/// OpenCode provider wiring, consumed by the key proxy slice.
pub(crate) struct Ai {
    /// OpenCode provider id. Empty for openai-compatible: the entry alias is used.
    pub opencode_id: &'static str,
    /// Extra OpenCode provider package, if the provider is not native.
    pub package: Option<&'static str>,
    /// Upstream base URL. Empty for openai-compatible: the entry base_url is used.
    pub upstream: &'static str,
    /// Header the proxy sets towards the upstream.
    pub upstream_auth: Auth,
    /// Header OpenCode sends to the proxy with the run token.
    pub client_auth: Auth,
    /// Request headers forwarded untouched besides content-type and accept.
    pub forward: &'static [&'static str],
    /// The (method, path) pairs the proxy forwards, relative to the base.
    pub paths: &'static [(&'static str, &'static str)],
    /// Requests answered with a fixed 404 without contacting the upstream
    /// (OpenAI's WebSocket upgrade probe; OpenCode then falls back to POST).
    pub decline: &'static [(&'static str, &'static str)],
    /// Keep the client's query string (Anthropic sends `?beta=true`).
    pub keep_query: bool,
}

pub(crate) struct Provider {
    pub kind: &'static str,
    pub label: &'static str,
    pub scope: Scope,
    /// An in-app consumer will use the value; the value is write-only.
    pub integrated: bool,
    /// Owner may reveal the value on loopback. Only kinds without a consumer.
    pub revealable: bool,
    pub rule: Rule,
    /// Which part of Subfloor will read the value, for display.
    pub consumer: Option<&'static str>,
    pub ai: Option<Ai>,
    /// GET probe for the Test action, relative to the AI base or absolute.
    pub probe: Option<&'static str>,
    /// Web search API for research, when research may use this key.
    pub search: Option<Search>,
}

impl Provider {
    /// A member may keep a key of this kind for their own runs: the AI
    /// providers OpenCode uses and the research search clients. The rest
    /// serves a project or the server and stays the owner's.
    pub(crate) fn personal(&self) -> bool {
        self.ai.is_some() || self.search.is_some()
    }
}

/// A research search client. Values are opened only by the daemon's own
/// search adapter and the Test probe; no child process ever receives one.
pub(crate) struct Search {
    /// Upstream API base, rebased by the loopback test hook like `probe`.
    pub upstream: &'static str,
    /// Header carrying the key towards the provider.
    pub auth: Auth,
    /// Statuses besides 401 and 403 that mean the key itself was refused
    /// (Brave answers an unknown subscription token with 422).
    pub rejects: &'static [u16],
}

const CHAT_PATHS: &[(&str, &str)] = &[("POST", "/chat/completions")];

pub(crate) static PROVIDERS: &[Provider] = &[
    Provider {
        kind: "openai",
        label: "OpenAI",
        scope: Scope::Both,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("opencode"),
        ai: Some(Ai {
            opencode_id: "openai",
            package: None,
            upstream: "https://api.openai.com/v1",
            upstream_auth: Auth::Bearer,
            client_auth: Auth::Bearer,
            forward: &[],
            paths: &[("POST", "/responses")],
            decline: &[("GET", "/responses")],
            keep_query: false,
        }),
        probe: Some("/models"),
        search: None,
    },
    Provider {
        kind: "anthropic",
        label: "Anthropic",
        scope: Scope::Both,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("opencode"),
        ai: Some(Ai {
            opencode_id: "anthropic",
            package: None,
            upstream: "https://api.anthropic.com/v1",
            upstream_auth: Auth::Header("x-api-key"),
            client_auth: Auth::Header("x-api-key"),
            forward: &["anthropic-version", "anthropic-beta"],
            paths: &[("POST", "/messages")],
            decline: &[],
            keep_query: true,
        }),
        probe: Some("/models"),
        search: None,
    },
    Provider {
        kind: "deepseek",
        label: "DeepSeek",
        scope: Scope::Both,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("opencode"),
        ai: Some(Ai {
            opencode_id: "deepseek",
            package: Some("@opencode/ai/providers/openai-compatible"),
            upstream: "https://api.deepseek.com",
            upstream_auth: Auth::Bearer,
            client_auth: Auth::Bearer,
            forward: &[],
            paths: CHAT_PATHS,
            decline: &[],
            keep_query: false,
        }),
        probe: Some("/models"),
        search: None,
    },
    Provider {
        kind: "ollama-cloud",
        label: "Ollama Cloud",
        scope: Scope::Both,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("opencode"),
        ai: Some(Ai {
            opencode_id: "ollama-cloud",
            package: Some("@opencode/ai/providers/openai-compatible"),
            upstream: "https://ollama.com/v1",
            upstream_auth: Auth::Bearer,
            client_auth: Auth::Bearer,
            forward: &[],
            paths: CHAT_PATHS,
            decline: &[],
            keep_query: false,
        }),
        probe: Some("/models"),
        // The same key serves OpenCode and, when chosen, research search.
        search: Some(Search {
            upstream: "https://ollama.com/api",
            auth: Auth::Bearer,
            rejects: &[],
        }),
    },
    Provider {
        kind: "openai-compatible",
        label: "OpenAI-compatible",
        scope: Scope::Both,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("opencode"),
        ai: Some(Ai {
            opencode_id: "",
            package: Some("@opencode/ai/providers/openai-compatible"),
            upstream: "",
            upstream_auth: Auth::Bearer,
            client_auth: Auth::Bearer,
            forward: &[],
            paths: CHAT_PATHS,
            decline: &[],
            keep_query: false,
        }),
        probe: Some("/models"),
        search: None,
    },
    Provider {
        kind: "github",
        label: "GitHub",
        scope: Scope::Project,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("github"),
        ai: None,
        probe: Some("https://api.github.com/user"),
        search: None,
    },
    Provider {
        kind: "brave",
        label: "Brave Search",
        scope: Scope::Global,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("research"),
        ai: None,
        // The cheapest authenticated call: one result for a fixed query
        // (counts as one search against the plan).
        probe: Some("https://api.search.brave.com/res/v1/web/search?q=subfloor&count=1"),
        search: Some(Search {
            upstream: "https://api.search.brave.com/res/v1",
            auth: Auth::Header("x-subscription-token"),
            rejects: &[422],
        }),
    },
    Provider {
        kind: "tavily",
        label: "Tavily",
        scope: Scope::Global,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("research"),
        ai: None,
        // Account usage: authenticated and free of credits.
        probe: Some("https://api.tavily.com/usage"),
        search: Some(Search {
            upstream: "https://api.tavily.com",
            auth: Auth::Bearer,
            rejects: &[],
        }),
    },
    // Jev, the model that scores submitted decisions (src/decisions/jev.rs).
    Provider {
        kind: "typesafe",
        label: "TypeSafe (Jev)",
        scope: Scope::Global,
        integrated: true,
        revealable: false,
        rule: Rule::Token,
        consumer: Some("decisions"),
        ai: None,
        // Lists model names: authenticated, and no text is sent.
        probe: Some("https://api.typesafe.ai/v1/models"),
        search: None,
    },
    Provider {
        kind: "cloudflare",
        label: "Cloudflare",
        scope: Scope::Both,
        integrated: false,
        revealable: true,
        rule: Rule::Token,
        consumer: None,
        ai: None,
        probe: Some("https://api.cloudflare.com/client/v4/user/tokens/verify"),
        search: None,
    },
    Provider {
        kind: "custom",
        label: "Other",
        scope: Scope::Both,
        integrated: false,
        revealable: true,
        rule: Rule::Text,
        consumer: None,
        ai: None,
        probe: None,
        search: None,
    },
];

/// OpenCode ids an openai-compatible alias may not take: the vault's own AI
/// kinds and OpenCode's other built-in providers, so a custom alias cannot
/// shadow one.
pub(crate) const RESERVED_ALIASES: &[&str] = &[
    "openai",
    "anthropic",
    "deepseek",
    "ollama-cloud",
    "opencode",
    "google",
    "google-vertex",
    "vertex",
    "openrouter",
    "groq",
    "mistral",
    "xai",
    "azure",
    "bedrock",
    "amazon-bedrock",
    "together",
    "togetherai",
    "fireworks",
    "fireworks-ai",
    "cerebras",
    "perplexity",
    "cohere",
    "github-copilot",
    "github-models",
];

pub(crate) fn find(kind: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.kind == kind)
}

/// TEST-ONLY hook. `SF_VAULT_UPSTREAM_<KIND>` (kind upper-cased, `-` as `_`,
/// e.g. `SF_VAULT_UPSTREAM_OLLAMA_CLOUD`) replaces the scheme, host and port
/// of that kind's built-in upstream and probe URL so the integration tests
/// never leave loopback. It is honoured only when the value is exactly
/// `http://127.0.0.1:<port>`; any other value is ignored. Nothing in
/// production sets it, and whoever can set the daemon's environment already
/// controls the daemon. openai-compatible entries use their own base URL.
pub(crate) fn test_origins() -> HashMap<&'static str, String> {
    PROVIDERS
        .iter()
        .filter(|p| p.kind != "openai-compatible" && p.probe.is_some())
        .filter_map(|p| {
            let var = format!(
                "SF_VAULT_UPSTREAM_{}",
                p.kind.to_ascii_uppercase().replace('-', "_")
            );
            let raw = std::env::var(var).ok()?;
            Some((p.kind, loopback_origin(&raw)?))
        })
        .collect()
}

/// `http://127.0.0.1:<port>` (an optional trailing slash is dropped), else None.
pub(crate) fn loopback_origin(raw: &str) -> Option<String> {
    let port = raw
        .trim_end_matches('/')
        .strip_prefix("http://127.0.0.1:")?;
    let ok = (1..=5).contains(&port.len())
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0);
    ok.then(|| format!("http://127.0.0.1:{port}"))
}

/// A built-in absolute URL with its origin replaced by a test origin; the
/// path (for example Anthropic's `/v1`) is kept.
pub(crate) fn rebase(url: &str, origin: Option<&str>) -> String {
    let Some(origin) = origin else {
        return url.to_owned();
    };
    let after_scheme = url.find("://").map_or(0, |i| i + 3);
    let path = url[after_scheme..]
        .find('/')
        .map_or("", |i| &url[after_scheme + i..]);
    format!("{origin}{path}")
}

/// The kinds a person may add: all of them for the server owner.
pub(crate) fn kinds(owner: bool) -> serde_json::Value {
    serde_json::Value::Array(
        PROVIDERS
            .iter()
            .filter(|p| owner || p.personal())
            .map(|p| {
                serde_json::json!({
                    "kind": p.kind, "label": p.label, "scope": p.scope,
                    "integrated": p.integrated, "revealable": p.revealable,
                    "consumer": p.consumer, "ai": p.ai.is_some(),
                    "key_page": super::key_pages::key_page(p.kind),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_the_rulings() {
        // Kept in step with the CHECK constraints in migrations 0055, 0056 and 0090.
        let kinds: Vec<_> = PROVIDERS.iter().map(|p| p.kind).collect();
        assert_eq!(
            kinds,
            [
                "openai",
                "anthropic",
                "deepseek",
                "ollama-cloud",
                "openai-compatible",
                "github",
                "brave",
                "tavily",
                "typesafe",
                "cloudflare",
                "custom"
            ]
        );
        let sql = include_str!("../../migrations/0055_vault.sql");
        let research = include_str!("../../migrations/0056_research.sql");
        let latest = include_str!("../../migrations/0090_decision_submissions.sql");
        for kind in &kinds {
            assert!(latest.contains(&format!("'{kind}'")), "{kind}");
        }
        // Integrated, global only, never an OpenCode provider or a search client.
        let jev = find("typesafe").unwrap();
        assert!(jev.scope.allows(false) && !jev.scope.allows(true));
        assert!(jev.ai.is_none() && jev.search.is_none() && jev.consumer == Some("decisions"));
        for p in PROVIDERS {
            // Revealable exactly for kinds with no in-app consumer.
            assert_eq!(p.revealable, matches!(p.kind, "custom" | "cloudflare"));
            assert_eq!(p.integrated, p.consumer.is_some());
            assert!(!(p.integrated && p.revealable));
            assert_eq!(p.ai.is_some(), p.consumer == Some("opencode"));
        }
        // Claude Code keeps its own browser sign-in; no Claude credential is stored.
        assert!(find("claude-token").is_none());
        assert!(!sql.contains("claude-token"));
        assert!(!find("github").unwrap().scope.allows(false));
        assert!(find("nope").is_none());
        // Search clients: integrated, global only, never an OpenCode provider.
        for kind in ["brave", "tavily"] {
            let p = find(kind).unwrap();
            assert!(p.integrated && !p.revealable && p.ai.is_none(), "{kind}");
            assert_eq!(p.consumer, Some("research"));
            assert!(p.scope.allows(false) && !p.scope.allows(true), "{kind}");
            assert!(p.search.is_some() && p.probe.is_some(), "{kind}");
        }
        // One Ollama key serves OpenCode and research search.
        let ollama = find("ollama-cloud").unwrap();
        assert!(ollama.ai.is_some() && ollama.search.is_some());
        let searchable: Vec<_> = PROVIDERS
            .iter()
            .filter(|p| p.search.is_some())
            .map(|p| p.kind)
            .collect();
        assert_eq!(searchable, ["ollama-cloud", "brave", "tavily"]);
        // The hint and global-only constraints name both kinds.
        let hint = research.split("vault_entries_check1 CHECK").nth(1).unwrap();
        let hint = hint.split(';').next().unwrap();
        let global = research
            .split("vault_entries_search_global")
            .nth(1)
            .unwrap();
        for kind in ["brave", "tavily"] {
            assert!(hint.contains(&format!("'{kind}'")), "{kind}");
            assert!(global.contains(&format!("'{kind}'")), "{kind}");
        }
    }

    #[test]
    fn s0_routes_and_test_origins() {
        let ai = |k: &str| find(k).unwrap().ai.as_ref().unwrap();
        assert_eq!(ai("openai").paths, [("POST", "/responses")]);
        assert_eq!(ai("openai").decline, [("GET", "/responses")]);
        assert_eq!(ai("anthropic").paths, [("POST", "/messages")]);
        assert!(ai("anthropic").keep_query && !ai("openai").keep_query);
        for k in ["deepseek", "ollama-cloud", "openai-compatible"] {
            assert_eq!(ai(k).paths, [("POST", "/chat/completions")], "{k}");
        }
        assert!(ai("openai").forward.is_empty());
        assert_eq!(
            ai("anthropic").forward,
            ["anthropic-version", "anthropic-beta"]
        );
        assert_eq!(
            loopback_origin("http://127.0.0.1:8080/").as_deref(),
            Some("http://127.0.0.1:8080")
        );
        for bad in [
            "https://127.0.0.1:8080",
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://127.0.0.1:70000",
            "http://127.0.0.1:80/v1",
            "http://localhost:80",
            "http://127.0.0.1:80@evil.test",
            "http://127.0.0.10:80",
        ] {
            assert!(loopback_origin(bad).is_none(), "{bad}");
        }
        let o = Some("http://127.0.0.1:9");
        assert_eq!(
            rebase("https://api.anthropic.com/v1", o),
            "http://127.0.0.1:9/v1"
        );
        assert_eq!(rebase("https://api.deepseek.com", o), "http://127.0.0.1:9");
        assert_eq!(
            rebase("https://api.github.com/user", o),
            "http://127.0.0.1:9/user"
        );
        assert_eq!(
            rebase("https://ollama.com/v1", None),
            "https://ollama.com/v1"
        );
    }

    #[test]
    fn value_rules() {
        let token = Rule::Token;
        assert!(token.check("sk-test-12345678").is_ok());
        assert!(token.check(&"a".repeat(8)).is_ok());
        assert!(token.check(&"a".repeat(8192)).is_ok());
        for bad in [
            "",
            "short",
            "1234567",
            "sk-test with space",
            "sk-test-\n123",
            "sk-test-é1234",
        ] {
            assert!(token.check(bad).is_err(), "{bad:?}");
        }
        assert!(token.check(&"a".repeat(8193)).is_err());
        let text = Rule::Text;
        assert!(text.check("x").is_ok());
        assert!(text.check("line one\nline two\r\n\ttabbed é ✓").is_ok());
        assert!(text.check(&"a".repeat(16 * 1024)).is_ok());
        for bad in ["", "  \n ", "bell\u{7}", "nul\0", "esc\u{1b}[31m"] {
            assert!(text.check(bad).is_err(), "{bad:?}");
        }
        assert!(text.check(&"a".repeat(16 * 1024 + 1)).is_err());
        // Errors never contain the value.
        let secret = "sk-test-secret value";
        assert!(!token.check(secret).unwrap_err().contains("secret"));
    }
}
