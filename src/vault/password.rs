//! The password on the vault: open it, and set, change, recover or start
//! over, which are one operation (`relock`). Each makes a new master key and
//! seals every value again, so an old key file opens nothing stored later.
//!
//! What may never happen is a value without a key. The next key file is on
//! disk and was opened from there with the password and with the code before
//! the database changes. The database changes in one transaction, and the key
//! id it holds decides at every start which file is the key
//! (`crypto::settle`). Old readable copies go only after that.
use super::{
    Error, Keyring, Lock, Vault,
    code::Code,
    crypto::{self, Found, Key, Settled},
    keeper,
    memory::Own,
    protected::{Password, Protected, Refused as Unopened},
    signing,
    store::{self, Failure, Refused},
};
use sqlx::{PgConnection, Postgres, Transaction};
use std::{sync::atomic::Ordering, time::Duration};
use tokio::time::Instant;

/// Wrong tries before each further one costs a minute.
const FREE: u32 = 5;
const WAIT: Duration = Duration::from_secs(60);

/// Wrong passwords since the last right one, in memory: only the owner can
/// try, and whoever has the disk does not ask this server.
#[derive(Default)]
pub(super) struct Tries {
    wrong: u32,
    until: Option<Instant>,
}

impl Tries {
    fn waits(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() < until)
    }

    fn failed(&mut self) {
        self.wrong += 1;
        if self.wrong > FREE {
            self.until = Some(Instant::now() + WAIT);
        }
    }
}

/// What opens the locked file.
pub(super) enum Proof {
    Password(Password),
    Code(Code),
}

pub(super) enum How {
    /// The first password.
    Set,
    Change(Password),
    Recover(Code),
    /// Every value dropped: password and code are both lost.
    Over,
}

/// Where tests cut `relock` off, as a crash or power cut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Written,
    Checked,
    Sealed,
    Committed,
    Moved,
    Told,
}

#[derive(Default)]
pub(super) struct Finished {
    id: Option<Vec<u8>>,
    kept: Option<String>,
}

impl Vault {
    /// Whether the key file is locked with a password.
    pub(super) fn protected(&self) -> bool {
        self.protected.load(Ordering::SeqCst)
    }

    fn file(&self) -> Result<Protected, Failure> {
        match crypto::load(&self.path) {
            Ok(Found::Protected(file)) => Ok(*file),
            Ok(Found::Readable(_)) => Err(Refused::Conflict("The vault has no password.").into()),
            Err(lock) => Err(Error::Locked(lock).into()),
        }
    }

    /// Open the locked file, within the tries.
    async fn prove(&self, tries: &mut Tries, proof: Proof) -> Result<Own<Key>, Failure> {
        let file = self.file()?;
        if tries.waits() {
            return Err(Refused::Wait.into());
        }
        let code = matches!(proof, Proof::Code(_));
        let opened = blocking(move || match proof {
            Proof::Password(password) => file.with_password(&password),
            Proof::Code(code) => file.with_code(&code),
        })
        .await?;
        match opened {
            Ok(key) => {
                *tries = Tries::default();
                Ok(key)
            }
            Err(Unopened::Memory) => Err(Refused::Memory.into()),
            Err(Unopened::Wrong) => {
                tries.failed();
                Err(Refused::Wrong { code }.into())
            }
        }
    }

    /// Enter the password after a start of the computer.
    pub(super) async fn unlock(&self, password: Password, remote: bool) -> Result<(), Failure> {
        let mut tries = self.tries.lock().await;
        let closed = match &*self.key.read().await {
            Keyring::Ready(_) => return Ok(()),
            Keyring::Locked(Lock::Password) => true,
            Keyring::Locked(lock) => return Err(Error::Locked(*lock).into()),
            Keyring::Empty => false,
        };
        if !closed {
            return Err(Refused::Conflict("The vault has no password.").into());
        }
        let key = self.prove(&mut tries, Proof::Password(password)).await?;
        let mut guard = self.key.write().await;
        let mut tx = self.db.begin().await?;
        // A locked file beside an empty database is adopted, as a readable one is.
        sqlx::query("INSERT INTO vault_keys(id,key_id) VALUES (1,$1) ON CONFLICT DO NOTHING")
            .bind(key.id())
            .execute(&mut *tx)
            .await?;
        let id: Vec<u8> = sqlx::query_scalar("SELECT key_id FROM vault_keys WHERE id=1")
            .fetch_one(&mut *tx)
            .await?;
        if id != key.id() {
            return Err(Error::Locked(Lock::DifferentKey).into());
        }
        store::event(&mut tx, None, "open", remote).await?;
        tx.commit().await?;
        *guard = Keyring::Ready(key);
        drop(guard);
        self.changed();
        self.hand_over().await;
        Ok(())
    }

    /// Lock the vault with `password` and `code` from now on. Returns the
    /// name under which a start over kept the file that was there.
    pub(super) async fn relock(
        &self,
        how: How,
        password: Password,
        code: Code,
        remote: bool,
    ) -> Result<Option<String>, Failure> {
        let mut tries = self.tries.lock().await;
        // An undone update puts the database back as it was, with the old id.
        if crate::server_update::in_flight(&self.state) {
            return Err(
                Refused::Conflict("An update is running. Try again when it is done.").into(),
            );
        }
        let action = match &how {
            How::Set => "set",
            How::Change(_) => "changed",
            How::Recover(_) => "recovered",
            How::Over => "reset",
        };
        let (set, over) = (matches!(how, How::Set), matches!(how, How::Over));
        // The key that opens the values now. None: what runs holds it, or
        // there are none.
        let proven = match how {
            How::Set if self.protected() => {
                return Err(Refused::Conflict("The vault already has a password.").into());
            }
            How::Set | How::Over => None,
            How::Change(old) => Some(self.prove(&mut tries, Proof::Password(old)).await?),
            How::Recover(code) => Some(self.prove(&mut tries, Proof::Code(code)).await?),
        };
        if set {
            self.settable().await?;
        }
        // What an earlier change left to do with the files comes first: the
        // next file may still be the one this database needs.
        let current = self.finish(over).await.map_err(|_| Error::Unsaved)?.id;

        // The slow part, before anything waits for the lock: agents go on.
        let path = self.path.clone();
        let (fresh, file, password, code) = blocking(move || {
            let fresh = Key::random().ok_or(Error::Unsaved)?;
            let file = Protected::new(&fresh, &password, &code).map_err(unopened)?;
            crypto::write_next(&path, &file, current.as_deref()).map_err(|_| Error::Unsaved)?;
            Ok::<_, Failure>((fresh, file, password, code))
        })
        .await??;
        self.step(Step::Written).await;
        let next = crypto::next(&self.path);
        let id = fresh.id().to_vec();
        let good = blocking(move || {
            let Ok(Found::Protected(read)) = crypto::load(&next) else {
                return Err(Error::Unsaved.into());
            };
            let opens = |key: Result<Own<Key>, Unopened>| {
                key.map(|key| key.master() == fresh.master())
                    .map_err(unopened)
            };
            let same = read.bytes() == file.bytes()
                && opens(read.with_password(&password))?
                && opens(read.with_code(&code))?;
            if same {
                Ok(fresh)
            } else {
                Err(Error::Unsaved.into())
            }
        })
        .await?;
        self.step(Step::Checked).await;
        let fresh = match good {
            Ok(fresh) => fresh,
            Err(e) => return Err(self.give_up(e)),
        };

        let mut guard = self.key.write().await;
        let readable = !over && matches!(&*guard, Keyring::Ready(_)) && !self.protected();
        let old = match (&proven, &*guard) {
            _ if over => None,
            (Some(key), _) | (None, Keyring::Ready(key)) => Some(&**key),
            (None, Keyring::Empty) => None,
            (None, Keyring::Locked(lock)) => {
                let lock = *lock;
                return Err(self.give_up(Error::Locked(lock).into()));
            }
        };
        let tx = match self
            .seal_again(old, &fresh, over, readable, action, remote)
            .await
        {
            Ok(tx) => tx,
            Err(e) => return Err(self.give_up(e)),
        };
        self.step(Step::Sealed).await;
        if !self.commit(tx, &id).await {
            return Err(self.give_up(Error::Unsaved.into()));
        }
        self.step(Step::Committed).await;
        if over {
            super::detect::never_compared();
        }
        // From here on the new file is the key, wherever it lies.
        *guard = Keyring::Ready(fresh);
        self.protected.store(true, Ordering::SeqCst);
        let kept = self.finish(false).await.unwrap_or_default().kept;
        drop(guard);
        self.step(Step::Told).await;
        self.changed();
        self.hand_over().await;
        Ok(kept)
    }

    /// A first password locks the key this database uses. A readable file
    /// that no record of this database names may be another database's only
    /// key: it is not ours to replace.
    async fn settable(&self) -> Result<(), Failure> {
        match &*self.key.read().await {
            Keyring::Ready(_) => Ok(()),
            Keyring::Locked(lock) => Err(Error::Locked(*lock).into()),
            Keyring::Empty if self.path.symlink_metadata().is_err() => Ok(()),
            Keyring::Empty => Err(Refused::Conflict(
                "A vault.key from another database is in its place. Move it away, then set a password.",
            )
            .into()),
        }
    }

    /// Nothing was agreed to: the next file goes, if it can.
    fn give_up(&self, e: Failure) -> Failure {
        let _ = std::fs::remove_file(crypto::next(&self.path));
        e
    }

    /// Everything sealed, under `fresh`, in one transaction still open.
    async fn seal_again(
        &self,
        old: Option<&Key>,
        fresh: &Key,
        over: bool,
        readable: bool,
        action: &str,
        remote: bool,
    ) -> Result<Transaction<'static, Postgres>, Failure> {
        let mut tx = self.db.begin().await?;
        // Whoever asks for the outcome (`landed`) waits for this transaction.
        sqlx::query("LOCK TABLE vault_keys IN EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await?;
        let now = key_id(&mut tx).await?;
        if !over
            && now
                .as_deref()
                .is_some_and(|now| old.is_none_or(|old| old.id() != now))
        {
            return Err(Error::Locked(Lock::DifferentKey).into());
        }
        let drop_old = readable
            || (over && now.as_deref().is_some_and(
                |id| matches!(crypto::load(&self.path), Ok(Found::Readable(key)) if key.id() == id),
            ));
        if over {
            sqlx::query(
                "UPDATE vault_entries SET sealed=NULL, previous=NULL, previous_until=NULL,
                    previous_hint=NULL, hint=NULL, fingerprint='', check_status=NULL,
                    checked_at=NULL, was_readable=false, revision=revision+1",
            )
            .execute(&mut *tx)
            .await?;
            // A release signs with a new key from here on.
            sqlx::query("UPDATE vault_signing_keys SET sealed=NULL")
                .execute(&mut *tx)
                .await?;
        } else if let Some(old) = old {
            entries(&mut tx, old, fresh, readable).await?;
            signing::seal_again(&mut tx, old, fresh).await?;
        }
        sqlx::query(
            "INSERT INTO vault_keys(id,key_id,old_files) VALUES (1,$1,$2)
             ON CONFLICT (id) DO UPDATE SET key_id=EXCLUDED.key_id, created_at=now(),
                old_files=coalesce(EXCLUDED.old_files,vault_keys.old_files), go_without=false",
        )
        .bind(fresh.id())
        .bind(if drop_old {
            Some("drop")
        } else if over {
            Some("keep")
        } else {
            None
        })
        .execute(&mut *tx)
        .await?;
        store::event(&mut tx, None, action, remote).await?;
        Ok(tx)
    }

    /// Whether the transaction took effect. A lost answer says nothing, so
    /// the database is asked again, for as long as it takes: until then
    /// neither key may seal anything, and the vault's lock is held.
    async fn commit(&self, tx: Transaction<'static, Postgres>, id: &[u8]) -> bool {
        #[cfg(test)]
        let lost = *self.lost.lock().unwrap();
        #[cfg(test)]
        let answer = match lost {
            Some(true) => tx.commit().await.and(Err(sqlx::Error::PoolTimedOut)),
            Some(false) => tx.rollback().await.and(Err(sqlx::Error::PoolTimedOut)),
            None => tx.commit().await,
        };
        #[cfg(not(test))]
        let answer = tx.commit().await;
        if answer.is_ok() {
            return true;
        }
        loop {
            match self.landed().await {
                Ok(now) => return now.as_deref() == Some(id),
                Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
            }
        }
    }

    async fn landed(&self) -> sqlx::Result<Option<Vec<u8>>> {
        let mut tx = self.db.begin().await?;
        sqlx::query("LOCK TABLE vault_keys IN EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await?;
        key_id(&mut tx).await
    }

    /// What is left to do with the files once the database agreed: move the
    /// next file into place, then keep or delete what was there before. Also
    /// at every start, for a server that ended in between. An error when it
    /// is not known that the key file is in its place.
    pub(super) async fn finish(&self, reset: bool) -> Result<Finished, ()> {
        type Row = (Vec<u8>, Option<String>, String);
        let row: sqlx::Result<Option<Row>> = sqlx::query_as(
            "SELECT key_id, old_files, to_char(now() AT TIME ZONE 'UTC', 'YYYYMMDD\"T\"HH24MISS\"Z\"')
             FROM vault_keys WHERE id=1",
        )
        .fetch_optional(&self.db)
        .await;
        let (id, old, stamp) = match row {
            Ok(Some(row)) => row,
            Ok(None) => return Ok(Finished::default()),
            Err(_) => {
                eprintln!("The vault's key files are put in order at the next start.");
                return Err(());
            }
        };
        let keep = (old.as_deref() == Some("keep")).then_some(stamp.as_str());
        let kept = match crypto::settle(&self.path, &id, keep, reset) {
            Ok(Settled::AsItWas) => None,
            Ok(Settled::Moved { kept }) => {
                self.step(Step::Moved).await;
                kept
            }
            Err(e) => {
                eprintln!(
                    "The vault's new key file waits beside the old one: {}",
                    e.kind()
                );
                return Err(());
            }
        };
        // Only once the file of this database is in its place and locked.
        let locked = matches!(crypto::load(&self.path), Ok(Found::Protected(f)) if f.id() == id);
        let done = match old.as_deref() {
            Some("drop") if locked => {
                let files = crypto::drop_readable(&self.path, &id);
                let copy = crate::server_update::drop_copy(&self.state);
                for e in [files.as_ref().err(), copy.as_ref().err()]
                    .into_iter()
                    .flatten()
                {
                    eprintln!(
                        "An old readable copy of the vault's key is still there: {}",
                        e.kind()
                    );
                }
                files.is_ok() && copy.is_ok_and(|gone| gone)
            }
            Some("keep") => locked,
            _ => false,
        };
        if done {
            let _ = sqlx::query("UPDATE vault_keys SET old_files=NULL WHERE id=1")
                .execute(&self.db)
                .await;
        }
        Ok(Finished {
            id: Some(id),
            kept: kept.and_then(|p| p.file_name()?.to_str().map(str::to_owned)),
        })
    }

    /// Give the keeper the key that opens this vault now, so that the next
    /// server of this computer start has it.
    pub(super) async fn hand_over(&self) {
        let Some(keeper) = self.keeper.get() else {
            return;
        };
        let handed = match &*self.key.read().await {
            Keyring::Ready(key) if self.protected() => keeper::Handed::of(key),
            _ => return,
        };
        if let Some(handed) = handed {
            keeper.give(handed).await;
        }
    }

    #[cfg(not(test))]
    async fn step(&self, _: Step) {}

    /// A test that waits for this step drops the work there.
    #[cfg(test)]
    async fn step(&self, step: Step) {
        let stop = *self.stop.lock().unwrap() == Some(step);
        if stop {
            self.stopped.notify_one();
            std::future::pending::<()>().await;
        }
    }
}

fn unopened(e: Unopened) -> Failure {
    match e {
        Unopened::Memory => Refused::Memory.into(),
        Unopened::Wrong => Error::Unsaved.into(),
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Failure> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| Error::Unsaved.into())
}

async fn key_id(conn: &mut PgConnection) -> sqlx::Result<Option<Vec<u8>>> {
    sqlx::query_scalar("SELECT key_id FROM vault_keys WHERE id=1")
        .fetch_optional(conn)
        .await
}

/// Seal every entry's current and previous value again and open both to
/// compare. What did not open before stays as it is.
async fn entries(
    conn: &mut PgConnection,
    old: &Key,
    fresh: &Key,
    readable: bool,
) -> Result<(), Failure> {
    let rows = sqlx::query_as::<_, store::Sealed>(
        "SELECT id, kind, version, project_id, alias, base_url, sealed, previous, owner_login
         FROM vault_entries WHERE sealed IS NOT NULL OR previous IS NOT NULL FOR UPDATE",
    )
    .fetch_all(&mut *conn)
    .await?;
    for row in rows {
        let again = |sealed: &Option<Vec<u8>>, version: i32| {
            let Some(value) = sealed
                .as_deref()
                .and_then(|sealed| old.open(&row.binding(version), sealed))
            else {
                return Ok(None);
            };
            fresh
                .reseal(&row.binding(version), &value)
                .map(|sealed| Some((sealed, value)))
                .ok_or(Error::Unsaved)
        };
        let now = again(&row.sealed, row.version)?;
        let before = again(&row.previous, row.version - 1)?;
        let fingerprint = now.as_ref().map(|(_, v)| fresh.fingerprint(v.as_bytes()));
        sqlx::query(
            "UPDATE vault_entries SET sealed=coalesce($2,sealed), previous=coalesce($3,previous),
                fingerprint=coalesce($4,fingerprint), was_readable=was_readable OR ($5 AND $2 IS NOT NULL)
             WHERE id=$1",
        )
        .bind(row.id)
        .bind(now.map(|(sealed, _)| sealed))
        .bind(before.map(|(sealed, _)| sealed))
        .bind(fingerprint)
        .bind(readable)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn five_tries_are_free_then_each_costs_a_minute() {
        let mut tries = Tries::default();
        for _ in 0..FREE {
            tries.failed();
            assert!(!tries.waits());
        }
        for _ in 0..3 {
            tries.failed();
            assert!(tries.waits());
            tokio::time::advance(WAIT - Duration::from_secs(1)).await;
            assert!(tries.waits());
            tokio::time::advance(Duration::from_secs(1)).await;
            assert!(!tries.waits());
        }
    }
}
