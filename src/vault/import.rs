//! One-way import of the owner's legacy plaintext OpenCode `account.json`
//! into the vault, then deletion of the file. This is the only code that
//! reads that file. Members' files are never read, imported or deleted.
use super::{
    Error,
    providers::{self, PROVIDERS},
    store::{Failure, NewEntry, Refused},
};
use crate::{
    Api, ApiError, App,
    auth::{LOCAL, LocalConnection, Operator},
    bad, conflict, denied,
};
use axum::{
    Json,
    extract::{Extension, State},
    http::StatusCode,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use zeroize::{Zeroize, Zeroizing};

pub(crate) const IMPORTED: &str =
    "Imported. The old key was stored in plain text: rotate it at the provider, then Rotate here.";
const NOT_DELETED: &str = "Imported, but the plaintext key file could not be deleted. Delete profiles/local/opencode/account.json on the server, then rotate the key at the provider and Rotate here.";
const NOT_FOUND: &str = "No plaintext OpenCode key file was found.";
const NOT_PRIVATE: &str = "The plaintext OpenCode key file is not a single regular file owned by the server account. Move it aside and add the key in Vault.";
const FIELDS: &str = "The plaintext OpenCode key file could not be read. Add the key in Vault, then delete the file.";
const RESERVED: &str = "The key file names a provider id that Subfloor reserves for another provider. Add the key in Vault by hand, then delete the file.";
const BAD_BASE: &str =
    "The key file's base URL cannot be used. Add the key in Vault by hand, then delete the file.";
const EXISTS: &str =
    "The vault already has a key for this provider. Nothing was imported and the file was kept.";
const STORE: &str = "The vault could not store the key. Check Settings → Vault; the file was kept.";

/// The owner's legacy file. Members' profiles are never consulted.
pub(crate) fn legacy_path(state: &Path) -> PathBuf {
    state.join("profiles/local/opencode/account.json")
}

/// Whether the owner's legacy file exists (any file type; never read here).
pub(crate) fn legacy_found(state: &Path) -> bool {
    legacy_path(state).symlink_metadata().is_ok()
}

// No Debug: carries the key.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Legacy {
    provider: String,
    base_url: String,
    api_key: String,
    models: Vec<String>,
}

impl Drop for Legacy {
    fn drop(&mut self) {
        self.api_key.zeroize();
    }
}

/// Read and check the file the way the retired profile reader did.
fn read(path: &Path) -> Result<Legacy, ApiError> {
    // SAFETY: geteuid takes no arguments.
    let uid = unsafe { libc::geteuid() };
    let meta = path
        .symlink_metadata()
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, NOT_FOUND.to_owned()))?;
    if !(meta.is_file() && meta.uid() == uid && meta.nlink() == 1 && meta.len() <= 65536) {
        return Err(conflict(NOT_PRIVATE));
    }
    let bytes = Zeroizing::new(std::fs::read(path).map_err(|_| conflict(NOT_PRIVATE))?);
    let legacy: Legacy = serde_json::from_slice(&bytes).map_err(|_| bad(FIELDS))?;
    let ok = crate::runner::opencode::endpoint(&legacy.base_url)
        && !legacy.api_key.is_empty()
        && legacy.provider.len() <= 32
        && !legacy.provider.contains('/')
        && !legacy.models.is_empty();
    if !ok {
        return Err(bad(FIELDS));
    }
    Ok(legacy)
}

/// Built-in kind only for its own id at its canonical base; anything else
/// becomes an openai-compatible entry whose alias is the file's provider id,
/// so saved `provider/model` lead choices keep their meaning.
fn target(
    provider: &str,
    base_url: &str,
) -> Result<(&'static providers::Provider, Option<String>, Option<String>), &'static str> {
    let same = |a: &str, b: &str| a.trim_end_matches('/') == b.trim_end_matches('/');
    if let Some(p) = PROVIDERS.iter().find(|p| {
        p.ai.as_ref().is_some_and(|ai| {
            !ai.opencode_id.is_empty() && ai.opencode_id == provider && same(ai.upstream, base_url)
        })
    }) {
        return Ok((p, None, None));
    }
    let p = providers::find("openai-compatible").ok_or(STORE)?;
    let alias = super::routes::alias(provider).map_err(|_| RESERVED)?;
    if !super::proxy::safe_base(base_url, super::proxy::daemon_port()) {
        return Err(BAD_BASE);
    }
    Ok((p, Some(alias), Some(base_url.to_owned())))
}

fn stored(f: Failure) -> ApiError {
    match f {
        Failure::Vault(Error::Db(e))
            if e.as_database_error()
                .is_some_and(|db| db.is_unique_violation()) =>
        {
            conflict(EXISTS)
        }
        Failure::Refused(Refused::Invalid(msg)) => bad(msg),
        _ => conflict(STORE),
    }
}

/// GET /api/vault/import: whether the owner's plaintext file exists.
pub(super) async fn status(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    Ok(Json(json!({"found": legacy_found(&app.cfg.state)})))
}

/// POST /api/vault/import: owner on physical loopback only.
pub(super) async fn import(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(local)): Extension<LocalConnection>,
) -> Api {
    if login != LOCAL || !local {
        return Err(denied());
    }
    let vault = super::get().map(|v| &**v).ok_or_else(|| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Vault unavailable".to_owned(),
        )
    })?;
    let path = legacy_path(&app.cfg.state);
    let legacy = read(&path)?;
    let (p, alias, base_url) = target(&legacy.provider, &legacy.base_url).map_err(conflict)?;
    let id = alias
        .as_deref()
        .or(p.ai.as_ref().map(|ai| ai.opencode_id))
        .unwrap_or_default()
        .to_owned();
    let models = super::routes::models(&legacy.models, &id).map_err(|_| bad(FIELDS))?;
    let existing = vault
        .candidates(LOCAL, p.kind, alias.as_deref(), None)
        .await?;
    if !existing.is_empty() {
        return Err(conflict(EXISTS));
    }
    let entry = NewEntry {
        owner: LOCAL.to_owned(),
        name: format!("OpenCode {id} (imported)"),
        provider: p,
        project: None,
        note: "Imported from the plaintext OpenCode key file.".to_owned(),
        expires: None,
        remind: 0,
        models,
        alias,
        base_url,
    };
    let created = vault
        .create(entry, &legacy.api_key, false)
        .await
        .map_err(stored)?;
    drop(legacy);
    let entry_id = created["id"]
        .as_str()
        .and_then(|s| uuid::Uuid::parse_str(s).ok());
    sqlx::query("INSERT INTO vault_events(entry_id,action,remote) VALUES ($1,'import',false)")
        .bind(entry_id)
        .execute(&vault.db)
        .await?;
    let deleted = std::fs::remove_file(&path).is_ok();
    Ok(Json(json!({
        "id": entry_id, "kind": p.kind, "provider": id, "deleted": deleted,
        "message": if deleted { IMPORTED } else { NOT_DELETED },
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_keeps_saved_choices() {
        let (p, alias, base) = target("openai", "https://api.openai.com/v1/").unwrap();
        assert!(p.kind == "openai" && alias.is_none() && base.is_none());
        let (p, ..) = target("anthropic", "https://api.anthropic.com/v1").unwrap();
        assert_eq!(p.kind, "anthropic");
        let (p, alias, base) = target("demo", "http://127.0.0.1:12345/v1").unwrap();
        assert_eq!(
            (p.kind, alias.as_deref(), base.as_deref()),
            (
                "openai-compatible",
                Some("demo"),
                Some("http://127.0.0.1:12345/v1")
            )
        );
        // A built-in id at another base cannot become an alias.
        assert_eq!(
            target("openai", "https://proxy.example.test/v1").err(),
            Some(RESERVED)
        );
        assert_eq!(
            target("Demo", "https://a.example.test").err(),
            Some(RESERVED)
        );
        assert_eq!(
            target("demo", "http://example.test/v1").err(),
            Some(BAD_BASE)
        );
    }

    #[test]
    fn file_checks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("account.json");
        assert_eq!(read(&path).err().unwrap().0, StatusCode::NOT_FOUND);
        let good = r#"{"provider":"demo","api_key":"sk-test-import-123","base_url":"http://127.0.0.1:9/v1","models":["m"]}"#;
        std::fs::write(&path, good).unwrap();
        let legacy = read(&path).ok().unwrap();
        assert_eq!(legacy.provider, "demo");
        for bad_file in [
            r#"{"provider":"demo","api_key":"","base_url":"http://127.0.0.1:9/v1","models":["m"]}"#,
            r#"{"provider":"demo","api_key":"k","base_url":"http://x.test/v1","models":["m"]}"#,
            r#"{"provider":"demo","api_key":"k","base_url":"http://127.0.0.1:9/v1","models":[]}"#,
            r#"{"provider":"demo","api_key":"k","base_url":"http://127.0.0.1:9/v1","models":["m"],"x":1}"#,
            "not json sk-test-import-123",
        ] {
            std::fs::write(&path, bad_file).unwrap();
            let err = read(&path).err().unwrap();
            assert_eq!(err.1, FIELDS);
        }
        std::fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/etc/hostname", &path).unwrap();
        assert_eq!(read(&path).err().unwrap().1, NOT_PRIVATE);
    }
}
