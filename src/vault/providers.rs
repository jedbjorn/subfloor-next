//! Static per-kind table. Later slices (key proxy, probes, OpenCode, GitHub) read the plain data here; nothing in this slice contacts a provider.
// Proxy, probe and consumer fields are read by those later slices.
#![allow(dead_code)]
use serde::Serialize;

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
    /// Request headers forwarded besides content-type and accept.
    pub forward: &'static [&'static str],
    /// Allowed (method, path) pairs relative to the base. To be confirmed in S0.
    pub paths: &'static [(&'static str, &'static str)],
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
}

const OPENAI_PATHS: &[(&str, &str)] = &[
    ("POST", "/responses"),
    ("POST", "/chat/completions"),
    ("GET", "/models"),
];
const CHAT_PATHS: &[(&str, &str)] = &[("POST", "/chat/completions"), ("GET", "/models")];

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
            forward: &["openai-beta"],
            paths: OPENAI_PATHS,
        }),
        probe: Some("/models"),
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
            paths: &[
                ("POST", "/messages"),
                ("POST", "/messages/count_tokens"),
                ("GET", "/models"),
            ],
        }),
        probe: Some("/models"),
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
            paths: &[
                ("POST", "/chat/completions"),
                ("POST", "/v1/chat/completions"),
                ("GET", "/models"),
                ("GET", "/v1/models"),
            ],
        }),
        probe: Some("/models"),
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
        }),
        probe: Some("/models"),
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
            paths: OPENAI_PATHS,
        }),
        probe: Some("/models"),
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

pub(crate) fn kinds() -> serde_json::Value {
    serde_json::Value::Array(
        PROVIDERS
            .iter()
            .map(|p| {
                serde_json::json!({
                    "kind": p.kind, "label": p.label, "scope": p.scope,
                    "integrated": p.integrated, "revealable": p.revealable,
                    "consumer": p.consumer, "ai": p.ai.is_some(),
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
        // Kept in step with the CHECK constraint in migrations/0055_vault.sql.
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
                "cloudflare",
                "custom"
            ]
        );
        let sql = include_str!("../../migrations/0055_vault.sql");
        for kind in &kinds {
            assert!(sql.contains(&format!("'{kind}'")), "{kind}");
        }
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
