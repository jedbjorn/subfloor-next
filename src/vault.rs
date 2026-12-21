//! Owner-only token vault: sealed values, one rotate spot, stash and reveal.
//! Values are sealed with a key file outside the database. No response, log
//! line, error or Debug output carries a value except the explicit reveal route.
mod crypto;
mod probe;
pub(crate) mod providers;
pub(crate) mod proxy;
mod routes;
pub(crate) mod scrub;
mod store;

pub(crate) use routes::routes;

use sqlx::PgPool;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};
use tokio::sync::{RwLock, RwLockReadGuard};
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) const LOCKED: &str = "Restore vault.key or reset the vault key and re-enter values.";
pub(crate) const KEY_FILE: &str =
    "The vault key file is not private. Keep vault.key at mode 0600 in a private directory.";
pub(crate) const UNREADABLE: &str = "This value could not be opened. Rotate it.";
pub(crate) const NO_VALUE: &str = "This entry needs a value. Paste it again with Rotate.";

static VAULT: OnceLock<Arc<Vault>> = OnceLock::new();

/// The process-wide vault, set once in `main` before any listener starts.
pub(crate) fn get() -> Option<&'static Arc<Vault>> {
    VAULT.get()
}

/// A decrypted value, zeroized on drop. Deliberately has no Debug, Display,
/// Clone or Serialize implementation: callers must ask for the text.
pub(crate) struct Secret(Zeroizing<String>);

impl Secret {
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum State {
    Empty,
    Ready,
    Locked,
}

enum Keyring {
    Empty,
    Ready(Box<crypto::Key>),
    Locked,
}

/// Fixed-message errors. Never carries provider or database text outward.
pub(crate) enum Error {
    Locked,
    KeyFile,
    Unreadable,
    /// The value was dropped by a key reset and has not been entered again.
    NoValue,
    Db(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

/// A resolved value for an in-app consumer. Models come from the global entry
/// even when a project entry overrides the key.
#[allow(dead_code)] // Read by the key proxy and consumer slices.
pub(crate) struct Resolved {
    pub id: Uuid,
    /// Value version, so a check result is never recorded on a newer value.
    pub version: i32,
    pub project_id: Option<Uuid>,
    pub alias: Option<String>,
    pub base_url: Option<String>,
    pub models: Vec<String>,
    pub value: Secret,
}

/// One entry opened for the Test probe.
pub(super) struct Target {
    pub version: i32,
    pub base_url: Option<String>,
    pub value: Secret,
}

/// Startup state: no database row is empty; a row needs the matching key file.
fn keyring(row: Option<&[u8]>, file: impl FnOnce() -> Option<crypto::Key>) -> Keyring {
    match row {
        None => Keyring::Empty,
        Some(id) => match file() {
            Some(key) if key.id() == id => Keyring::Ready(Box::new(key)),
            _ => Keyring::Locked,
        },
    }
}

type Hook = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct Vault {
    db: PgPool,
    path: PathBuf,
    key: RwLock<Keyring>,
    hooks: Mutex<Vec<Hook>>,
}

/// Load the key state and publish the process-wide vault.
pub(crate) async fn init(db: PgPool, path: PathBuf) -> anyhow::Result<Arc<Vault>> {
    anyhow::ensure!(
        path.is_absolute(),
        "Set SF_VAULT_KEY_FILE to an absolute path"
    );
    let vault = Arc::new(Vault::open(db, path).await?);
    if vault.state().await == State::Locked {
        eprintln!("Token vault locked. {LOCKED}");
    }
    VAULT
        .set(vault.clone())
        .map_err(|_| anyhow::anyhow!("vault already initialised"))?;
    Ok(vault)
}

impl Vault {
    async fn open(db: PgPool, path: PathBuf) -> sqlx::Result<Self> {
        let id = sqlx::query_scalar::<_, Vec<u8>>("SELECT key_id FROM vault_keys WHERE id=1")
            .fetch_optional(&db)
            .await?;
        let key = keyring(id.as_deref(), || crypto::load(&path));
        Ok(Self {
            db,
            path,
            key: RwLock::new(key),
            hooks: Mutex::default(),
        })
    }

    pub(crate) async fn state(&self) -> State {
        match *self.key.read().await {
            Keyring::Empty => State::Empty,
            Keyring::Ready(_) => State::Ready,
            Keyring::Locked => State::Locked,
        }
    }

    /// Register a callback run after every committed change (a scrubber
    /// rebuilds its needles here). Hooks must not block.
    pub(crate) fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        self.hooks.lock().expect("vault hooks").push(Arc::new(hook));
    }

    fn changed(&self) {
        let hooks = self.hooks.lock().expect("vault hooks").clone();
        for hook in hooks {
            hook();
        }
    }

    /// A ready key for reading values.
    async fn reader(&self) -> Result<RwLockReadGuard<'_, Keyring>, Error> {
        let key = self.key.read().await;
        match *key {
            Keyring::Ready(_) => Ok(key),
            _ => Err(Error::Locked),
        }
    }

    /// A ready key for sealing values, creating the key file on first write.
    /// Holding the guard keeps a reset from swapping the key mid-write.
    async fn writer(&self) -> Result<RwLockReadGuard<'_, Keyring>, Error> {
        {
            let key = self.key.read().await;
            match *key {
                Keyring::Ready(_) => return Ok(key),
                Keyring::Locked => return Err(Error::Locked),
                Keyring::Empty => {}
            }
        }
        let mut key = self.key.write().await;
        if matches!(*key, Keyring::Empty) {
            // A valid key file without a database row is adopted (for example
            // after restoring an empty database next to an existing key).
            let (made, created) = match crypto::load(&self.path) {
                Some(found) => (found, false),
                None => (crypto::create(&self.path).ok_or(Error::KeyFile)?, true),
            };
            let saved = sqlx::query("INSERT INTO vault_keys(id,key_id) VALUES (1,$1)")
                .bind(made.id())
                .execute(&self.db)
                .await;
            if let Err(e) = saved {
                if created {
                    let _ = std::fs::remove_file(&self.path);
                }
                return Err(e.into());
            }
            *key = Keyring::Ready(Box::new(made));
        }
        let key = key.downgrade();
        match *key {
            Keyring::Ready(_) => Ok(key),
            _ => Err(Error::Locked),
        }
    }

    /// The current value of `kind` for a project: the project entry if there is
    /// one, else the global entry. `alias` selects an openai-compatible entry.
    #[allow(dead_code)] // Called by the key proxy and consumer slices.
    pub(crate) async fn resolve(
        &self,
        kind: &str,
        alias: Option<&str>,
        project: Option<Uuid>,
    ) -> Result<Option<Resolved>, Error> {
        let rows = self.candidates(kind, alias, project).await?;
        let Some((entry, models)) = store::pick(rows) else {
            return Ok(None);
        };
        let guard = self.reader().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::Locked);
        };
        let sealed = entry.sealed.as_deref().ok_or(Error::NoValue)?;
        let value = key
            .open(entry.id, kind, entry.version, sealed)
            .ok_or(Error::Unreadable)?;
        Ok(Some(Resolved {
            id: entry.id,
            version: entry.version,
            project_id: entry.project_id,
            alias: entry.alias,
            base_url: entry.base_url,
            models,
            value: Secret(value),
        }))
    }

    /// Every current value plus previous values still inside their grace
    /// window, for exact-match redaction. Unopenable rows are skipped.
    pub(crate) async fn scrub_values(&self) -> Result<Vec<Secret>, Error> {
        let rows = sqlx::query_as::<_, (Uuid, String, i32, Option<Vec<u8>>, Option<Vec<u8>>)>(
            "SELECT id, kind, version, sealed,
                    CASE WHEN previous_until > now() THEN previous END
             FROM vault_entries",
        )
        .fetch_all(&self.db)
        .await?;
        let guard = self.reader().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::Locked);
        };
        let mut out = Vec::new();
        for (id, kind, version, sealed, previous) in rows {
            if let Some(v) = sealed.and_then(|s| key.open(id, &kind, version, &s)) {
                out.push(Secret(v));
            }
            if let Some(v) = previous.and_then(|s| key.open(id, &kind, version - 1, &s)) {
                out.push(Secret(v));
            }
        }
        Ok(out)
    }

    /// One entry's value for the Test probe, by id. None when there is no
    /// such entry.
    pub(super) async fn open_entry(&self, id: Uuid) -> Result<Option<Target>, Error> {
        let row = sqlx::query_as::<_, (String, i32, Option<String>, Option<Vec<u8>>)>(
            "SELECT kind, version, base_url, sealed FROM vault_entries WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&self.db)
        .await?;
        let Some((kind, version, base_url, sealed)) = row else {
            return Ok(None);
        };
        let guard = self.reader().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::Locked);
        };
        let sealed = sealed.ok_or(Error::NoValue)?;
        let value = key
            .open(id, &kind, version, &sealed)
            .ok_or(Error::Unreadable)?;
        Ok(Some(Target {
            version,
            base_url,
            value: Secret(value),
        }))
    }

    /// Store a check result for one value version. Returns the stored
    /// `checked_at` (as the listing renders it), or None when the entry was
    /// rotated or deleted meanwhile. `test` also records an audit event.
    pub(super) async fn record_check(
        &self,
        id: Uuid,
        version: i32,
        status: &str,
        test: Option<bool>,
    ) -> Result<Option<serde_json::Value>, Error> {
        let mut tx = self.db.begin().await?;
        let at: Option<serde_json::Value> = sqlx::query_scalar(
            "UPDATE vault_entries SET check_status=$3, checked_at=now()
             WHERE id=$1 AND version=$2 RETURNING to_jsonb(checked_at)",
        )
        .bind(id)
        .bind(version)
        .bind(status)
        .fetch_optional(&mut *tx)
        .await?;
        if let (Some(_), Some(remote)) = (&at, test) {
            sqlx::query("INSERT INTO vault_events(entry_id,action,remote) VALUES ($1,'test',$2)")
                .bind(id)
                .bind(remote)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(at)
    }

    /// Record that a consumer used an entry.
    pub(crate) async fn touch(&self, id: Uuid) -> Result<(), Error> {
        sqlx::query("UPDATE vault_entries SET last_used_at=now() WHERE id=$1")
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}

/// What notifications need to know about one entry. Never a name or value.
pub(crate) struct Notice {
    pub project_id: Option<Uuid>,
    pub expires_at: Option<i64>,
    pub rejected: bool,
    pub unreadable: bool,
}

/// Whether the vault is locked, plus every entry that has an expiry, a failed
/// check or a lost value. `None` when there is no vault or the read fails.
pub(crate) async fn notices() -> Option<(bool, Vec<Notice>)> {
    let vault = get()?;
    let locked = vault.state().await == State::Locked;
    let rows = sqlx::query_as::<_, (Option<Uuid>, Option<i64>, bool, bool)>(
        "SELECT project_id, extract(epoch FROM expires_at)::bigint,
                coalesce(check_status = 'rejected', false), sealed IS NULL
         FROM vault_entries
         WHERE expires_at IS NOT NULL OR check_status = 'rejected' OR sealed IS NULL",
    )
    .fetch_all(&vault.db)
    .await
    .ok()?;
    let notices = rows
        .into_iter()
        .map(|(project_id, expires_at, rejected, unreadable)| Notice {
            project_id,
            expires_at,
            rejected,
            unreadable,
        })
        .collect();
    Some((locked, notices))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_states() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("vault.key");
        let state = |k: &Keyring| match k {
            Keyring::Empty => State::Empty,
            Keyring::Ready(_) => State::Ready,
            Keyring::Locked => State::Locked,
        };
        // No row: empty, and the key file is not even read.
        assert!(state(&keyring(None, || unreachable!())) == State::Empty);
        let key = crypto::create(&path).unwrap();
        let id = key.id().to_vec();
        assert!(state(&keyring(Some(&id), || crypto::load(&path))) == State::Ready);
        // Key file missing.
        let aside = path.with_file_name("aside.key");
        std::fs::rename(&path, &aside).unwrap();
        assert!(state(&keyring(Some(&id), || crypto::load(&path))) == State::Locked);
        // A different key file in its place.
        crypto::create(&path).unwrap();
        assert!(state(&keyring(Some(&id), || crypto::load(&path))) == State::Locked);
        // Restored original.
        std::fs::rename(&aside, &path).unwrap();
        assert!(state(&keyring(Some(&id), || crypto::load(&path))) == State::Ready);
        // Reset: a committed replacement matches only the new id.
        let next = crypto::Pending::new(&path).unwrap();
        let fresh = next.id().to_vec();
        next.commit().unwrap();
        assert!(state(&keyring(Some(&id), || crypto::load(&path))) == State::Locked);
        assert!(state(&keyring(Some(&fresh), || crypto::load(&path))) == State::Ready);
    }
}
