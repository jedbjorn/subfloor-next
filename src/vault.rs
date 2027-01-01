//! Token vault: sealed values, one rotate spot, stash and reveal. An entry
//! belongs to one person: the server owner, or a member with a key for their
//! own runs. Nobody lists, uses or changes another person's entry.
//! Values are sealed with a key file outside the database, which a password
//! locks (`password`). No response, log line, error or Debug output carries a
//! value except the explicit reveal route, and none a password or key.
pub(crate) mod accounts;
#[allow(dead_code)] // The command line makes them, the server reads them.
mod code;
mod crypto;
#[cfg(test)]
mod db_tests;
pub(crate) mod detect;
pub(crate) mod import;
pub(crate) mod keeper;
pub(crate) mod key_pages;
pub(crate) mod memory;
mod password;
mod probe;
mod protected;
pub(crate) mod providers;
pub(crate) mod proxy;
mod routes;
pub(crate) mod scrub;
pub(crate) mod signing;
mod store;

pub(crate) use routes::routes;

use crate::auth::LOCAL;
use sqlx::PgPool;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::{RwLock, RwLockReadGuard};
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) const KEY_FILE: &str =
    "The vault key file is not private. Keep vault.key at mode 0600 in a private directory.";
pub(crate) const UNREADABLE: &str = "This value could not be opened. Rotate it.";
pub(crate) const NO_VALUE: &str = "This entry needs a value. Paste it again with Rotate.";
pub(crate) const UNSAVED: &str =
    "The new vault key could not be saved, so nothing changed. Check the free disk space.";

/// What waits for the password says so, to the owner and to a member.
pub(crate) const WAITS: &str = "Waits for the vault password";
pub(crate) const MEMBER_WAITS: &str =
    "The vault is closed until the server owner opens it. Your work then goes on by itself.";

pub(crate) fn wait_line(login: &str) -> &'static str {
    if login == crate::auth::LOCAL {
        WAITS
    } else {
        MEMBER_WAITS
    }
}

static VAULT: OnceLock<Arc<Vault>> = OnceLock::new();

/// The process-wide vault, set once in `main` before any listener starts.
pub(crate) fn get() -> Option<&'static Arc<Vault>> {
    VAULT.get()
}

/// The vault waits for its password after a start of the computer. Whatever
/// needs a vault value asks this before it takes work, and waits: nothing
/// starts, fails or counts as a try.
pub(crate) async fn closed() -> bool {
    match get() {
        Some(vault) => vault.lock().await == Some(Lock::Password),
        None => false,
    }
}

/// A decrypted value, zeroized on drop. Deliberately has no Debug, Display,
/// Clone or Serialize implementation: callers must ask for the text.
pub(crate) struct Secret(Zeroizing<String>);

impl Secret {
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    /// A credential read from outside the vault (the owner's `gh` sign-in),
    /// held under the same rules as a vault value.
    pub(crate) fn outside(value: Zeroizing<String>) -> Self {
        Self(value)
    }

    /// A value made up by a test (tests outside the vault module cannot
    /// reach the private field).
    #[cfg(test)]
    pub(crate) fn for_tests(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum State {
    Empty,
    Ready,
    Locked,
}

/// Why the vault is locked. Each reason has its own remedy: a loose but
/// correct key file only needs its permissions fixed, never a reset.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Lock {
    /// No file at the key path.
    Missing,
    /// A file is there but fails the privacy checks: mode, owner, links or path.
    NotPrivate,
    /// A private file that is not this database's key, or sealed values
    /// without any key record.
    DifferentKey,
    /// Nobody entered the password since this computer started.
    Password,
    /// A later version wrote the file.
    Newer,
}

impl Lock {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Lock::Missing => {
                "vault.key is missing. Restore it and restart, or reset the vault key."
            }
            Lock::NotPrivate => "vault.key is not private. Run chmod 600 on it and restart.",
            Lock::DifferentKey => {
                "vault.key does not match this database. Restore the right file and restart, or reset the vault key."
            }
            Lock::Password => "The vault is closed. Open it with the password on the Vault page.",
            Lock::Newer => "A newer Subfloor wrote vault.key. Update Subfloor.",
        }
    }
}

enum Keyring {
    Empty,
    Ready(memory::Own<crypto::Key>),
    Locked(Lock),
}

/// Fixed-message errors. Never carries provider or database text outward.
pub(crate) enum Error {
    Locked(Lock),
    /// The value was dropped by a key reset and has not been entered again.
    NoValue,
    KeyFile,
    /// The next key file or its values could not be saved: all is as it was.
    Unsaved,
    Unreadable,
    Db(sqlx::Error),
}

impl From<sqlx::Error> for Error {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

/// A resolved value for an in-app consumer. Models come from the global entry
/// even when a project entry overrides the key.
#[allow(dead_code)] // Whole metadata for whoever resolves a key.
pub(crate) struct Resolved {
    pub id: Uuid,
    /// Value version, so a check result is never recorded on a newer value.
    pub version: i32,
    pub project_id: Option<Uuid>,
    pub alias: Option<String>,
    pub base_url: Option<String>,
    pub models: Vec<String>,
    pub value: Secret,
    /// A member's entry: its base URL may only name a public address.
    pub member: bool,
}

/// A stored value and the entry it belongs to, for redaction and exposure
/// findings. `previous` marks a value already rotated out (grace window).
pub(crate) struct Tagged {
    pub entry: Uuid,
    pub previous: bool,
    pub value: Secret,
}

/// One entry opened for the Test probe.
pub(super) struct Target {
    pub version: i32,
    pub base_url: Option<String>,
    pub value: Secret,
    /// A member's entry: its base URL may only name a public address.
    pub member: bool,
}

/// Startup state: no key record is empty unless sealed values exist (a
/// partial restore); a record needs the matching key file. A file locked with
/// a password is closed until `held`, the keeper's key, or the password opens it.
fn keyring(
    row: Option<&[u8]>,
    sealed: bool,
    file: Result<crypto::Found, Lock>,
    held: impl FnOnce(&[u8]) -> Option<memory::Own<crypto::Key>>,
) -> Keyring {
    use crypto::Found;
    match (row, file) {
        (None, _) if sealed => Keyring::Locked(Lock::DifferentKey),
        // Without the password nobody can tell whether it is the right one.
        (None, Ok(Found::Protected(file))) => match held(file.id()) {
            Some(key) => Keyring::Ready(key),
            None => Keyring::Locked(Lock::Password),
        },
        (None, _) => Keyring::Empty,
        (Some(id), Ok(found)) if found.id() != id => Keyring::Locked(Lock::DifferentKey),
        (Some(_), Ok(Found::Readable(key))) => Keyring::Ready(key),
        (Some(id), Ok(Found::Protected(_))) => match held(id) {
            Some(key) => Keyring::Ready(key),
            None => Keyring::Locked(Lock::Password),
        },
        (Some(_), Err(lock)) => Keyring::Locked(lock),
    }
}

type Hook = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct Vault {
    db: PgPool,
    path: PathBuf,
    /// The state folder, where the last update left a copy of the database.
    state: PathBuf,
    key: RwLock<Keyring>,
    /// The key file is locked with a password.
    protected: AtomicBool,
    /// One password at a time, and how many were wrong.
    tries: tokio::sync::Mutex<password::Tries>,
    keeper: OnceLock<keeper::Keeper>,
    hooks: Mutex<Vec<Hook>>,
    #[cfg(test)]
    stop: Mutex<Option<password::Step>>,
    #[cfg(test)]
    stopped: tokio::sync::Notify,
    /// The commit's answer is lost: after it took effect, or before.
    #[cfg(test)]
    lost: Mutex<Option<bool>>,
}

impl Vault {
    /// The key file, so harness sandboxes can hide it and its kept copies.
    pub(crate) fn key_path(&self) -> &Path {
        &self.path
    }
}

/// A symlinked state directory must not read as "not private": resolve the
/// key file's parent once, here.
fn canonical(path: PathBuf) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => parent
            .canonicalize()
            .map_or_else(|_| path.clone(), |p| p.join(name)),
        _ => path,
    }
}

/// Load the key state and publish the process-wide vault.
pub(crate) async fn init(db: PgPool, path: PathBuf, state: &Path) -> anyhow::Result<Arc<Vault>> {
    anyhow::ensure!(
        path.is_absolute(),
        "Set SF_VAULT_KEY_FILE to an absolute path"
    );
    let keeper = keeper::Keeper::new(keeper::prepare(state)?);
    let vault = Vault::open(db, canonical(path), state.to_owned(), Some(keeper)).await?;
    let vault = Arc::new(vault);
    if let Some(lock) = vault.lock().await {
        eprintln!("Token vault locked. {}", lock.message());
    }
    VAULT
        .set(vault.clone())
        .map_err(|_| anyhow::anyhow!("vault already initialised"))?;
    let watched = vault.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            if watched.keeper.get().is_some_and(keeper::Keeper::lost) {
                watched.hand_over().await;
            }
        }
    });
    Ok(vault)
}

impl Vault {
    async fn open(
        db: PgPool,
        path: PathBuf,
        state: PathBuf,
        keeper: Option<keeper::Keeper>,
    ) -> sqlx::Result<Self> {
        let vault = Self {
            db,
            path,
            state,
            key: RwLock::new(Keyring::Empty),
            protected: AtomicBool::default(),
            tries: Default::default(),
            keeper: OnceLock::new(),
            hooks: Mutex::default(),
            #[cfg(test)]
            stop: Mutex::default(),
            #[cfg(test)]
            stopped: Default::default(),
            #[cfg(test)]
            lost: Mutex::default(),
        };
        let held = match &keeper {
            Some(keeper) => keeper.take().await,
            None => None,
        };
        if let Some(keeper) = keeper {
            let _ = vault.keeper.set(keeper);
        }
        vault.load(held).await?;
        Ok(vault)
    }

    /// The key state at a start, after the files of a cut-off change are in
    /// order.
    async fn load(&self, held: Option<keeper::Handed>) -> sqlx::Result<()> {
        let _ = self.finish(false).await;
        let id = sqlx::query_scalar::<_, Vec<u8>>("SELECT key_id FROM vault_keys WHERE id=1")
            .fetch_optional(&self.db)
            .await?;
        let sealed = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT FROM vault_entries WHERE sealed IS NOT NULL OR previous IS NOT NULL)
                OR EXISTS (SELECT FROM vault_signing_keys WHERE sealed IS NOT NULL)",
        )
        .fetch_one(&self.db)
        .await?;
        let file = crypto::load(&self.path);
        let protected = matches!(file, Ok(crypto::Found::Protected(_)));
        let key = keyring(id.as_deref(), sealed, file, |id| held?.key(id));
        if let (None, Keyring::Ready(key)) = (&id, &key) {
            // As the first write or the password adopts it.
            sqlx::query("INSERT INTO vault_keys(id,key_id) VALUES (1,$1)")
                .bind(key.id())
                .execute(&self.db)
                .await?;
        }
        self.protected.store(protected, Ordering::SeqCst);
        *self.key.write().await = key;
        Ok(())
    }

    pub(crate) async fn state(&self) -> State {
        match *self.key.read().await {
            Keyring::Empty => State::Empty,
            Keyring::Ready(_) => State::Ready,
            Keyring::Locked(_) => State::Locked,
        }
    }

    /// Why the vault is locked, if it is.
    pub(crate) async fn lock(&self) -> Option<Lock> {
        match *self.key.read().await {
            Keyring::Locked(lock) => Some(lock),
            _ => None,
        }
    }

    /// Register a callback run after every committed change (a scrubber
    /// rebuilds its needles here). Hooks must not block.
    pub(crate) fn on_change(&self, hook: impl Fn() + Send + Sync + 'static) {
        self.hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::new(hook));
    }

    fn changed(&self) {
        let hooks = self
            .hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for hook in hooks {
            hook();
        }
    }

    /// A ready key for reading values.
    async fn reader(&self) -> Result<RwLockReadGuard<'_, Keyring>, Error> {
        let key = self.key.read().await;
        match *key {
            Keyring::Ready(_) => Ok(key),
            Keyring::Locked(lock) => Err(Error::Locked(lock)),
            Keyring::Empty => Err(Error::NoValue),
        }
    }

    /// A ready key for sealing values, creating the key file on first write.
    /// Holding the guard keeps a reset from swapping the key mid-write.
    async fn writer(&self) -> Result<RwLockReadGuard<'_, Keyring>, Error> {
        {
            let key = self.key.read().await;
            match *key {
                Keyring::Ready(_) => return Ok(key),
                Keyring::Locked(lock) => return Err(Error::Locked(lock)),
                Keyring::Empty => {}
            }
        }
        let mut key = self.key.write().await;
        if matches!(*key, Keyring::Empty) {
            // A valid key file without a database row is adopted (for example
            // after restoring an empty database next to an existing key).
            let (made, created) = match crypto::load(&self.path) {
                Ok(crypto::Found::Readable(found)) => (found, false),
                Err(Lock::Missing) => (crypto::create(&self.path).ok_or(Error::KeyFile)?, true),
                Ok(crypto::Found::Protected(_)) => return Err(Error::Locked(Lock::Password)),
                Err(_) => return Err(Error::KeyFile),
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
            *key = Keyring::Ready(made);
        }
        let key = key.downgrade();
        match *key {
            Keyring::Ready(_) => Ok(key),
            Keyring::Locked(lock) => Err(Error::Locked(lock)),
            Keyring::Empty => Err(Error::KeyFile),
        }
    }

    /// `login`'s current value of `kind` for a project: the project entry if it has
    /// a value, else the global entry. A project entry emptied by a key reset
    /// falls back to the global entry, which still works. `alias` selects an
    /// openai-compatible entry. Never another person's entry: without one of
    /// their own there is no value.
    pub(crate) async fn resolve(
        &self,
        login: &str,
        kind: &str,
        alias: Option<&str>,
        project: Option<Uuid>,
    ) -> Result<Option<Resolved>, Error> {
        let rows = self.candidates(login, kind, alias, project).await?;
        let Some((entry, models)) = store::pick(rows) else {
            return Ok(None);
        };
        let guard = self.reader().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::NoValue);
        };
        let sealed = entry.sealed.as_deref().ok_or(Error::NoValue)?;
        let value = key
            .open(&entry.binding(kind, entry.version), sealed)
            .ok_or(Error::Unreadable)?;
        Ok(Some(Resolved {
            id: entry.id,
            version: entry.version,
            project_id: entry.project_id,
            alias: entry.alias,
            base_url: entry.base_url,
            models,
            value: Secret(value),
            member: entry.owner_login != LOCAL,
        }))
    }

    /// Everyone's current values plus previous values still inside their grace
    /// window, for exact-match redaction, each with its entry. Unopenable
    /// rows are skipped.
    pub(crate) async fn scrub_values(&self) -> Result<Vec<Tagged>, Error> {
        let rows = sqlx::query_as::<_, store::Sealed>(
            "SELECT id, kind, version, project_id, alias, base_url, sealed,
                    CASE WHEN previous_until > now() THEN previous END AS previous, owner_login
             FROM vault_entries ORDER BY owner_login<>'local', created_at",
        )
        .fetch_all(&self.db)
        .await?;
        let guard = self.reader().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::NoValue);
        };
        let mut out = Vec::new();
        for row in rows {
            if let Some(v) = row
                .sealed
                .as_ref()
                .and_then(|s| key.open(&row.binding(row.version), s))
            {
                out.push(Tagged {
                    entry: row.id,
                    previous: false,
                    value: Secret(v),
                });
            }
            if let Some(v) = row
                .previous
                .as_ref()
                .and_then(|s| key.open(&row.binding(row.version - 1), s))
            {
                out.push(Tagged {
                    entry: row.id,
                    previous: true,
                    value: Secret(v),
                });
            }
        }
        Ok(out)
    }

    /// One entry's value for the Test probe, by id. None when there is no
    /// such entry.
    pub(super) async fn open_entry(&self, id: Uuid) -> Result<Option<Target>, Error> {
        let row = sqlx::query_as::<_, store::Sealed>(
            "SELECT id, kind, version, project_id, alias, base_url, sealed, NULL::bytea AS previous, owner_login
             FROM vault_entries WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&self.db)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let guard = self.reader().await?;
        let Keyring::Ready(key) = &*guard else {
            return Err(Error::NoValue);
        };
        let sealed = row.sealed.as_deref().ok_or(Error::NoValue)?;
        let value = key
            .open(&row.binding(row.version), sealed)
            .ok_or(Error::Unreadable)?;
        Ok(Some(Target {
            version: row.version,
            base_url: row.base_url,
            value: Secret(value),
            member: row.owner_login != LOCAL,
        }))
    }

    /// Store a check result for one value version. Returns the stored
    /// `checked_at` (as the listing renders it), or None when the entry was
    /// rotated or deleted meanwhile. `test` also records an audit event.
    /// `base_url` is the one the check used: a base URL edit meanwhile clears
    /// the result, and a late check must not restore one.
    pub(crate) async fn record_check(
        &self,
        id: Uuid,
        version: i32,
        base_url: Option<&str>,
        status: &str,
        test: Option<bool>,
    ) -> Result<Option<serde_json::Value>, Error> {
        let mut tx = self.db.begin().await?;
        let at: Option<serde_json::Value> = sqlx::query_scalar(
            "UPDATE vault_entries SET check_status=$3, checked_at=now()
             WHERE id=$1 AND version=$2 AND base_url IS NOT DISTINCT FROM $4
             RETURNING to_jsonb(checked_at)",
        )
        .bind(id)
        .bind(version)
        .bind(status)
        .bind(base_url)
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
    /// Its reminder to rotate has come.
    pub rotate: bool,
    pub rejected: bool,
    pub unreadable: bool,
}

/// The vault as a whole, for the server owner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Standing {
    Fine,
    /// Its key lies readable on the disk, and the owner has not said so be it.
    Unprotected,
    /// It waits for the password.
    Closed,
    /// Something is wrong with the key file.
    Locked,
}

/// How the vault stands, plus every entry of `login` that has an expiry, a rotation
/// reminder, a failed check or a lost value. `None` when there is no vault or the read fails.
pub(crate) async fn notices(login: &str) -> Option<(Standing, Vec<Notice>)> {
    let vault = get()?;
    let standing = match vault.lock().await {
        Some(Lock::Password) => Standing::Closed,
        Some(_) => Standing::Locked,
        None if !vault.protected()
            && sqlx::query_scalar("SELECT EXISTS(SELECT FROM vault_keys WHERE NOT go_without)")
                .fetch_one(&vault.db)
                .await
                .ok()? =>
        {
            Standing::Unprotected
        }
        None => Standing::Fine,
    };
    let rows = sqlx::query_as::<_, (Option<Uuid>, Option<i64>, bool, bool, bool)>(
        "SELECT project_id, extract(epoch FROM expires_at)::bigint,
                coalesce(check_status = 'rejected', false), sealed IS NULL,
                coalesce(coalesce(rotated_at,created_at)+make_interval(days=>rotate_days)<=now(), false)
         FROM vault_entries v
         WHERE (expires_at IS NOT NULL OR rotate_days IS NOT NULL OR check_status = 'rejected' OR sealed IS NULL)
           AND owner_login=$1
           AND ($1='local' OR project_id IS NULL
                OR EXISTS(SELECT FROM members m WHERE m.login=$1 AND m.project_id=v.project_id))",
    )
    .bind(login)
    .fetch_all(&vault.db)
    .await
    .ok()?;
    let notices = rows
        .into_iter()
        .map(
            |(project_id, expires_at, rejected, unreadable, rotate)| Notice {
                project_id,
                expires_at,
                rotate: rotate && !unreadable,
                rejected,
                unreadable,
            },
        )
        .collect();
    Some((standing, notices))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn startup_states() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap().join("vault.key");
        let state = |k: &Keyring| match k {
            Keyring::Empty => (State::Empty, None),
            Keyring::Ready(_) => (State::Ready, None),
            Keyring::Locked(lock) => (State::Locked, Some(*lock)),
        };
        let ready = (State::Ready, None);
        let locked = |lock| (State::Locked, Some(lock));
        let keyring =
            |row: Option<&[u8]>, sealed| keyring(row, sealed, crypto::load(&path), |_| None);
        // No row: empty, whether or not a readable key file is there.
        assert_eq!(state(&keyring(None, false)), (State::Empty, None));
        // No row but sealed values: someone restored part of a database.
        assert_eq!(state(&keyring(None, true)), locked(Lock::DifferentKey));
        let key = crypto::create(&path).unwrap();
        let id = key.id().to_vec();
        assert_eq!(state(&keyring(None, false)), (State::Empty, None));
        assert_eq!(state(&keyring(Some(&id), true)), ready);
        // Key file missing.
        let aside = path.with_file_name("aside.key");
        std::fs::rename(&path, &aside).unwrap();
        assert_eq!(state(&keyring(Some(&id), true)), locked(Lock::Missing));
        // A different key file in its place.
        crypto::create(&path).unwrap();
        assert_eq!(state(&keyring(Some(&id), true)), locked(Lock::DifferentKey));
        // Restored original, first with loose permissions.
        std::fs::rename(&aside, &path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(state(&keyring(Some(&id), true)), locked(Lock::NotPrivate));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(state(&keyring(Some(&id), true)), ready);
        // Every lock reason names its own remedy; only a loose file omits reset.
        assert!(Lock::NotPrivate.message().contains("chmod 600"));
        assert!(!Lock::NotPrivate.message().contains("reset"));
        assert!(Lock::Missing.message().contains("reset"));
        assert!(Lock::DifferentKey.message().contains("reset"));
    }
}
