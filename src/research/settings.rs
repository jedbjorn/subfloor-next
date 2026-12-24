//! The server-wide web switch for research. `Native` (the default) lets each
//! harness use its own web tools in research runs. A client (Ollama, Brave,
//! Tavily) means research uses only that provider, with the global vault key
//! of the person whose research it is. There is no fallback, to another web
//! or to another person's key: when theirs is missing or rejected the setting
//! stays as chosen and their research is not ready until they act.
//! Key values are never opened here; only vault metadata is read.
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Extension, State},
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;

pub fn routes() -> Router<App> {
    Router::new().route("/api/research/settings", get(read).put(write))
}

/// Picking a client whose key is not in the Vault.
pub(crate) const NEEDS_KEY: &str = "Add this client's key in the Vault first.";
/// Not ready: the chosen client's global key is missing or was dropped by a key reset.
pub(crate) const KEY_MISSING: &str =
    "Research is paused until you add your key for the chosen client in Settings → Vault.";
/// Not ready: the provider refused the chosen client's key on its last check.
pub(crate) const KEY_REJECTED: &str =
    "Research is paused because the provider rejected the chosen client's key.";
/// Not ready: the vault cannot open any key.
pub(crate) const VAULT_LOCKED: &str = "Research is paused because the vault is locked.";
const UNKNOWN: &str = "Choose Native or a listed client.";
const STALE: &str = "Research settings changed elsewhere; reload and try again.";
const FIELDS: &str = "Check the request fields.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Backend {
    Native,
    Ollama,
    Brave,
    Tavily,
}

impl Backend {
    /// Native first, then the clients in the order the picker shows them.
    pub(crate) const ALL: [Backend; 4] = [
        Backend::Native,
        Backend::Ollama,
        Backend::Brave,
        Backend::Tavily,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Backend::Native => "native",
            Backend::Ollama => "ollama",
            Backend::Brave => "brave",
            Backend::Tavily => "tavily",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Backend::Native => "Native",
            Backend::Ollama => "Ollama",
            Backend::Brave => "Brave",
            Backend::Tavily => "Tavily",
        }
    }

    /// The vault kind holding a client's key; None for Native. The Ollama
    /// Cloud key is the same entry OpenCode uses.
    pub(crate) fn vault_kind(self) -> Option<&'static str> {
        match self {
            Backend::Native => None,
            Backend::Ollama => Some("ollama-cloud"),
            Backend::Brave => Some("brave"),
            Backend::Tavily => Some("tavily"),
        }
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.id() == raw)
    }
}

/// A client's global vault key, from metadata only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Key {
    Present,
    /// No global entry, or its value was dropped by a key reset.
    Missing,
    /// The last Test or key-proxy use was refused by the provider.
    Rejected,
}

fn key_state(row: Option<(bool, bool)>) -> Key {
    match row {
        Some((true, false)) => Key::Present,
        Some((true, true)) => Key::Rejected,
        _ => Key::Missing,
    }
}

/// Why the chosen backend cannot be used now, as a fixed sentence; None when ready.
fn readiness(backend: Backend, key: Key, locked: bool) -> Option<&'static str> {
    match (backend, key) {
        (Backend::Native, _) => None,
        (_, Key::Missing) => Some(KEY_MISSING),
        (_, Key::Rejected) => Some(KEY_REJECTED),
        (_, Key::Present) if locked => Some(VAULT_LOCKED),
        (_, Key::Present) => None,
    }
}

/// Whether the owner may pick `backend`. A rejected key may still be picked
/// (a check can be wrong); research then reports it as not ready.
fn choosable(backend: Backend, key: Key) -> Result<(), &'static str> {
    match (backend, key) {
        (Backend::Native, _) => Ok(()),
        (_, Key::Missing) => Err(NEEDS_KEY),
        _ => Ok(()),
    }
}

/// The current setting and each client's key state.
pub(crate) struct Status {
    pub backend: Backend,
    pub revision: i64,
    /// Key state per client, in `Backend::ALL` order without Native.
    pub keys: Vec<(Backend, Key)>,
    pub locked: bool,
}

impl Status {
    pub(crate) fn key(&self, backend: Backend) -> Key {
        self.keys
            .iter()
            .find(|(b, _)| *b == backend)
            .map_or(Key::Missing, |(_, k)| *k)
    }

    /// None when research can use the chosen backend; else the fixed reason.
    pub(crate) fn not_ready(&self) -> Option<&'static str> {
        readiness(self.backend, self.key(self.backend), self.locked)
    }

    fn json(&self) -> Value {
        let options: Vec<Value> = Backend::ALL
            .into_iter()
            .map(|b| {
                let key = b.vault_kind().map(|_| self.key(b));
                let page = b.vault_kind().map(crate::vault::key_pages::key_page);
                json!({"id": b.id(), "label": b.label(), "key": key, "key_page": page})
            })
            .collect();
        let message = self.not_ready();
        let mut out = json!({
            "backend": self.backend, "revision": self.revision,
            "options": options, "ready": message.is_none(),
        });
        if let Some(message) = message {
            out["message"] = json!(message);
        }
        out
    }
}

#[allow(dead_code)] // Read by the research run slices.
/// The chosen backend. Errors are returned, never replaced by Native: a run
/// must not switch on native web tools when the owner chose a client.
pub(crate) async fn current(db: &PgPool) -> sqlx::Result<Backend> {
    let raw: String = sqlx::query_scalar("SELECT backend FROM research_settings")
        .fetch_one(db)
        .await?;
    Backend::parse(&raw).ok_or_else(|| sqlx::Error::Decode("unknown research backend".into()))
}

/// The setting plus `login`'s own key states, from vault metadata only.
pub(crate) async fn status(db: &PgPool, login: &str) -> sqlx::Result<Status> {
    let (raw, revision): (String, i64) =
        sqlx::query_as("SELECT backend, revision FROM research_settings")
            .fetch_one(db)
            .await?;
    let backend = Backend::parse(&raw)
        .ok_or_else(|| sqlx::Error::Decode("unknown research backend".into()))?;
    let kinds: Vec<&str> = Backend::ALL.iter().filter_map(|b| b.vault_kind()).collect();
    let rows: Vec<(String, bool, bool)> = sqlx::query_as(
        "SELECT kind, sealed IS NOT NULL, coalesce(check_status = 'rejected', false)
         FROM vault_entries WHERE project_id IS NULL AND alias IS NULL AND kind = ANY($1)
           AND owner_login=$2",
    )
    .bind(&kinds)
    .bind(login)
    .fetch_all(db)
    .await?;
    let keys = Backend::ALL
        .into_iter()
        .filter_map(|b| {
            let kind = b.vault_kind()?;
            let row = rows
                .iter()
                .find(|(k, _, _)| k == kind)
                .map(|(_, sealed, rejected)| (*sealed, *rejected));
            Some((b, key_state(row)))
        })
        .collect();
    let locked = match crate::vault::get() {
        Some(v) => v.state().await == crate::vault::State::Locked,
        None => true,
    };
    Ok(Status {
        backend,
        revision,
        keys,
        locked,
    })
}

/// Any signed-in login may read the setting; only the owner changes it.
async fn read(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    Ok(Json(status(&app.db, &login).await?.json()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    revision: i64,
    backend: String,
}

async fn write(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    body: Bytes,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let choice: Choice = serde_json::from_slice(&body).map_err(|_| bad(FIELDS))?;
    let backend = Backend::parse(&choice.backend).ok_or_else(|| bad(UNKNOWN))?;
    let before = status(&app.db, &login).await?;
    if before.revision != choice.revision {
        return Err(conflict(STALE));
    }
    choosable(backend, before.key(backend)).map_err(bad)?;
    sqlx::query(
        "UPDATE research_settings
         SET revision = revision + (backend IS DISTINCT FROM $2)::integer, backend = $2,
             updated_at = CASE WHEN backend IS DISTINCT FROM $2 THEN now() ELSE updated_at END
         WHERE revision = $1 RETURNING revision",
    )
    .bind(choice.revision)
    .bind(backend.id())
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(|| conflict(STALE))?;
    app.private_changed(&login);
    Ok(Json(status(&app.db, &login).await?.json()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backends_match_the_migration() {
        let sql = include_str!("../../migrations/0056_research.sql");
        for b in Backend::ALL {
            assert!(sql.contains(&format!("'{}'", b.id())), "{b:?}");
            assert_eq!(Backend::parse(b.id()), Some(b));
            if let Some(kind) = b.vault_kind() {
                let p = crate::vault::providers::find(kind).unwrap();
                assert!(p.search.is_some() && p.integrated, "{kind}");
            }
        }
        assert_eq!(Backend::ALL[0], Backend::Native);
        assert_eq!(Backend::Native.vault_kind(), None);
        assert_eq!(Backend::Ollama.vault_kind(), Some("ollama-cloud"));
        for bad in ["", "Native", "ollama-cloud", "searxng", "brave "] {
            assert_eq!(Backend::parse(bad), None, "{bad:?}");
        }
        assert_eq!(serde_json::to_value(Backend::Tavily).unwrap(), "tavily");
    }

    #[test]
    fn key_states() {
        assert_eq!(key_state(None), Key::Missing);
        assert_eq!(key_state(Some((true, false))), Key::Present);
        assert_eq!(key_state(Some((true, true))), Key::Rejected);
        // A value dropped by a key reset counts as missing.
        assert_eq!(key_state(Some((false, false))), Key::Missing);
        assert_eq!(key_state(Some((false, true))), Key::Missing);
    }

    #[test]
    fn readiness_never_falls_back() {
        for key in [Key::Present, Key::Missing, Key::Rejected] {
            for locked in [false, true] {
                assert_eq!(readiness(Backend::Native, key, locked), None);
            }
        }
        for b in [Backend::Ollama, Backend::Brave, Backend::Tavily] {
            assert_eq!(readiness(b, Key::Present, false), None);
            assert_eq!(readiness(b, Key::Missing, false), Some(KEY_MISSING));
            assert_eq!(readiness(b, Key::Rejected, false), Some(KEY_REJECTED));
            assert_eq!(readiness(b, Key::Present, true), Some(VAULT_LOCKED));
            assert_eq!(readiness(b, Key::Missing, true), Some(KEY_MISSING));
        }
    }

    #[test]
    fn choosing_needs_a_key() {
        assert_eq!(choosable(Backend::Native, Key::Missing), Ok(()));
        assert_eq!(choosable(Backend::Brave, Key::Missing), Err(NEEDS_KEY));
        assert_eq!(choosable(Backend::Tavily, Key::Present), Ok(()));
        assert_eq!(choosable(Backend::Ollama, Key::Rejected), Ok(()));
    }

    #[test]
    fn status_json_shape() {
        let status = |backend, brave| Status {
            backend,
            revision: 3,
            keys: vec![
                (Backend::Ollama, Key::Present),
                (Backend::Brave, brave),
                (Backend::Tavily, Key::Missing),
            ],
            locked: false,
        };
        let out = status(Backend::Brave, Key::Present).json();
        assert_eq!(out["backend"], "brave");
        assert_eq!(out["revision"], 3);
        assert_eq!(out["ready"], true);
        assert!(out.get("message").is_none());
        let ids: Vec<_> = out["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| (o["id"].as_str().unwrap(), o["key"].clone()))
            .collect();
        assert_eq!(
            ids,
            [
                ("native", Value::Null),
                ("ollama", json!("present")),
                ("brave", json!("present")),
                ("tavily", json!("missing")),
            ]
        );
        // The key is deleted later: the choice stays, research is not ready.
        let gone = status(Backend::Brave, Key::Missing).json();
        assert_eq!(gone["backend"], "brave");
        assert_eq!(gone["ready"], false);
        assert_eq!(gone["message"], KEY_MISSING);
        let rejected = status(Backend::Brave, Key::Rejected).json();
        assert_eq!(rejected["message"], KEY_REJECTED);
        // Native ignores keys.
        assert_eq!(status(Backend::Native, Key::Missing).json()["ready"], true);
        for message in [
            NEEDS_KEY,
            KEY_MISSING,
            KEY_REJECTED,
            VAULT_LOCKED,
            UNKNOWN,
            STALE,
        ] {
            assert_eq!(message.matches(". ").count(), 0, "{message}");
            assert!(message.ends_with('.'), "{message}");
        }
    }
}
