//! The password: whatever happens in between, a vault opens with the old or
//! the new password and has every value it had.
use super::*;
use crate::vault::{
    code::{CODE, Code},
    password::{How, Step},
    protected::Password,
};
use std::path::Path;

const OTHER_CODE: &str = "SFK1-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-ZZZZ-";
const MEMBER: &str = "one@example.com";

fn password(name: &str) -> Password {
    Password::chosen(&format!("the {name} example password")).unwrap()
}

fn code() -> Code {
    Code::read(CODE).unwrap()
}

/// Another valid one: all ones, whose check group is worked out here.
fn other_code() -> Code {
    (0..1u32 << 20)
        .find_map(|n| {
            let digit = |i: u32| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ"[(n >> (5 * i) & 31) as usize];
            let check: String = (0..4).rev().map(|i| digit(i) as char).collect();
            Code::read(&format!("{OTHER_CODE}{check}"))
        })
        .unwrap()
}

/// Every value dropped, and a vault locked with a new password. Returns the
/// name of the previous file if it was kept.
pub(super) async fn start_over(v: &Vault) -> Option<String> {
    v.relock(How::Over, password("fresh"), code(), false)
        .await
        .ok()
        .unwrap()
}

async fn set(v: &Vault, name: &str) {
    let done = v.relock(How::Set, password(name), code(), false).await;
    assert!(done.is_ok());
}

async fn change(v: &Vault, from: &str, to: &str) -> Result<Option<String>, Failure> {
    v.relock(How::Change(password(from)), password(to), code(), true)
        .await
}

/// One of everything that is sealed.
async fn fill(c: &Case, v: &Vault) {
    for sql in [
        format!("INSERT INTO operators(login) VALUES('{MEMBER}')"),
        format!(
            "INSERT INTO members(project_id,login,role) VALUES('{}','{MEMBER}','user')",
            c.project
        ),
    ] {
        c.exec(&sql).await;
    }
    add(
        v,
        new("OpenAI", "openai", None),
        "sk-test-global-0123456789",
    )
    .await;
    add(
        v,
        new("GitHub", "github", Some(c.project)),
        "ghp_example0000-project",
    )
    .await;
    let url = "https://llm.example.test/v1";
    add(
        v,
        compat("Own", "own-llm", url, None),
        "sk-test-compat-0123456789",
    )
    .await;
    let mine = NewEntry {
        owner: MEMBER.to_owned(),
        ..new("Mine", "openai", None)
    };
    add(v, mine, "sk-test-member-0123456789").await;
    let id = add(v, new("Rotated", "custom", None), "sk-test-before-0123").await;
    let rotated = v.rotate(id, 1, "sk-test-after-0123", None, providers::find, false);
    assert!(rotated.await.is_ok());
    v.signing_key(c.project).await.ok().unwrap();
}

/// Every value, previous value and signing key as it opens now.
async fn all(c: &Case, v: &Vault) -> Vec<String> {
    let mut all: Vec<String> = values(v).await;
    let public = v.signing_key(c.project).await.ok().unwrap();
    all.push(public.line());
    // Ed25519 signs the same text the same way with the same key.
    let signed = v.sign_release(c.project, &public, b"a release").await;
    all.push(signed.ok().unwrap());
    all
}

async fn open(v: &Vault, name: &str) -> bool {
    v.unlock(password(name), false).await.is_ok()
}

/// Run until `step` and no further, as a crash there does.
async fn cut(v: &Vault, step: Step, how: How, to: &str, code: Code) {
    *v.stop.lock().unwrap() = Some(step);
    tokio::select! {
        biased;
        () = v.stopped.notified() => {}
        _ = v.relock(how, password(to), code, false) => panic!("{step:?} was not reached"),
    }
}

/// Whether any file below the folder has these bytes in it.
fn found(folder: &Path, bytes: &[u8]) -> bool {
    std::fs::read_dir(folder).unwrap().flatten().any(|e| {
        let path = e.path();
        if path.is_dir() {
            return found(&path, bytes);
        }
        let text = std::fs::read(&path).unwrap();
        text.windows(bytes.len()).any(|w| w == bytes)
    })
}

pub(super) async fn any_step_can_be_the_last(case: &mut impl AsyncFnMut() -> Case) {
    use Step::*;
    for step in [Written, Checked, Sealed, Committed, Moved, Told] {
        let agreed = !matches!(step, Written | Checked | Sealed);
        let c = case().await;
        let v = c.vault().await;
        fill(&c, &v).await;
        let had = all(&c, &v).await;
        let readable = std::fs::read(c.path()).unwrap();

        // The first password.
        cut(&v, step, How::Set, "first", code()).await;
        drop(v);
        let v = c.vault().await;
        if agreed {
            assert_eq!(v.lock().await, Some(Lock::Password), "{step:?}");
            assert!(!found(c.dir.path(), &readable), "{step:?}");
            assert!(open(&v, "first").await, "{step:?}");
        } else {
            assert_eq!(v.state().await, State::Ready, "{step:?}");
            assert!(!v.protected());
            assert_eq!(std::fs::read(c.path()).unwrap(), readable);
        }
        assert!(!crypto::next(&c.path()).exists(), "{step:?}");
        assert_eq!(all(&c, &v).await, had, "{step:?}");
        if !agreed {
            set(&v, "first").await;
        }

        // Another one. The file from before opens nothing afterwards.
        let old = std::fs::read(c.path()).unwrap();
        cut(&v, step, How::Change(password("first")), "second", code()).await;
        drop(v);
        let v = c.vault().await;
        assert_eq!(v.lock().await, Some(Lock::Password), "{step:?}");
        let (now, not) = if agreed {
            ("second", "first")
        } else {
            ("first", "second")
        };
        assert!(!open(&v, not).await && open(&v, now).await, "{step:?}");
        assert_eq!(all(&c, &v).await, had, "{step:?}");
        if agreed {
            let new = std::fs::read(c.path()).unwrap();
            std::fs::write(c.path(), &old).unwrap();
            let thief = c.vault().await;
            assert_eq!(thief.lock().await, Some(Lock::DifferentKey));
            assert!(!open(&thief, "first").await);
            std::fs::write(c.path(), new).unwrap();
        }

        // The recovery code, which is another one afterwards.
        cut(&v, step, How::Recover(code()), "third", other_code()).await;
        drop(v);
        let v = c.vault().await;
        let now = if agreed { "third" } else { now };
        assert!(open(&v, now).await, "{step:?}");
        assert_eq!(all(&c, &v).await, had, "{step:?}");
        let again = v.relock(
            How::Recover(code()),
            password("fourth"),
            other_code(),
            false,
        );
        assert_eq!(again.await.is_ok(), !agreed, "{step:?}");
        let now = if agreed { now } else { "fourth" };

        // Start over: all values are there, or none and the locked file is kept.
        let old = std::fs::read(c.path()).unwrap();
        cut(&v, step, How::Over, "fifth", code()).await;
        drop(v);
        let v = c.vault().await;
        let (now, not) = if agreed {
            ("fifth", now)
        } else {
            (now, "fifth")
        };
        assert!(!open(&v, not).await && open(&v, now).await, "{step:?}");
        if agreed {
            assert!(values(&v).await.is_empty());
            let kept: Vec<_> = std::fs::read_dir(c.dir.path())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".old"))
                .map(|e| std::fs::read(e.path()).unwrap())
                .collect();
            assert_eq!(kept, [old], "{step:?}");
        } else {
            assert_eq!(all(&c, &v).await, had, "{step:?}");
        }
    }
}

pub(super) async fn a_lost_answer_is_asked_again(c: Case) {
    let v = c.vault().await;
    fill(&c, &v).await;
    let had = all(&c, &v).await;
    for (took, name) in [
        (false, "first"),
        (true, "first"),
        (false, "second"),
        (true, "second"),
    ] {
        *v.lost.lock().unwrap() = Some(took);
        let how = if name == "first" {
            How::Set
        } else {
            How::Change(password("first"))
        };
        let done = v.relock(how, password(name), code(), false).await;
        assert_eq!(done.is_ok(), took);
        assert!(took || matches!(done, Err(Failure::Vault(Error::Unsaved))));
        // This server goes on with the right key, and so does the next.
        assert_eq!(all(&c, &v).await, had);
        let next = c.vault().await;
        match (took, name) {
            (false, "first") => assert_eq!(next.state().await, State::Ready),
            (false, _) => assert!(open(&next, "first").await),
            (true, _) => assert!(open(&next, name).await),
        }
        assert_eq!(all(&c, &next).await, had);
    }
}

pub(super) async fn what_cannot_be_saved_changes_nothing(c: Case) {
    let v = c.vault().await;
    fill(&c, &v).await;
    // One that no longer opened: another entry's value in its place.
    let lost = add(&v, new("Lost", "custom", None), "sk-test-lost-0123").await;
    c.exec(&format!(
        "UPDATE vault_entries SET sealed=(SELECT sealed FROM vault_entries WHERE name='OpenAI') WHERE id='{lost}'"
    ))
    .await;
    let bytes = format!("SELECT sealed FROM vault_entries WHERE id='{lost}'");
    let sealed: Vec<u8> = c.scalar(&bytes).await;
    let had = all(&c, &v).await;
    let before = std::fs::read(c.path()).unwrap();
    let same = async |v: &Vault| {
        assert_eq!(all(&c, v).await, had);
        assert_eq!(std::fs::read(c.path()).unwrap(), before);
        assert!(!crypto::next(&c.path()).exists() && !v.protected());
        assert_eq!(all(&c, &c.vault().await).await, had);
    };
    let try_it = async || v.relock(How::Set, password("first"), code(), false).await;

    // No room, or no right, for the next file. Root writes anywhere.
    let mode = |mode| {
        std::fs::set_permissions(c.dir.path(), std::fs::Permissions::from_mode(mode)).unwrap()
    };
    mode(0o500);
    if std::fs::write(c.dir.path().join("probe"), "").is_err() {
        assert!(matches!(
            try_it().await,
            Err(Failure::Vault(Error::Unsaved))
        ));
        same(&v).await;
    }
    mode(0o700);
    let _ = std::fs::remove_file(c.dir.path().join("probe"));
    // The database refuses the last of the values.
    c.exec("CREATE FUNCTION full_disk() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RAISE EXCEPTION ''no space''; END'").await;
    c.exec("CREATE TRIGGER full_disk BEFORE UPDATE OF sealed ON vault_signing_keys FOR EACH ROW EXECUTE FUNCTION full_disk()").await;
    assert!(matches!(try_it().await, Err(Failure::Vault(Error::Db(_)))));
    same(&v).await;
    c.exec("DROP TRIGGER full_disk ON vault_signing_keys").await;
    // It refuses at the commit itself.
    c.exec("CREATE CONSTRAINT TRIGGER full_disk AFTER INSERT OR UPDATE ON vault_keys DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION full_disk()").await;
    assert!(matches!(
        try_it().await,
        Err(Failure::Vault(Error::Unsaved))
    ));
    same(&v).await;
    c.exec("DROP TRIGGER full_disk ON vault_keys").await;

    // Then it works, and the value nobody could open is as it was.
    assert!(try_it().await.is_ok());
    assert_eq!(all(&c, &v).await, had);
    assert_eq!(c.scalar::<Vec<u8>>(&bytes).await, sealed);
}

pub(super) async fn a_committed_next_file_survives_a_failed_read(c: Case) {
    let v = c.vault().await;
    add(&v, new_entry(), "example value saved before password").await;
    let had = values(&v).await;
    cut(&v, Step::Committed, How::Set, "first", code()).await;
    let next = crypto::next(&c.path());
    let pending = std::fs::read(&next).unwrap();
    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o644)).unwrap();
    let again = v.relock(How::Set, password("second"), code(), false).await;
    assert!(matches!(again, Err(Failure::Vault(Error::Unsaved))));
    assert_eq!(std::fs::read(&next).unwrap(), pending);

    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o600)).unwrap();
    let restarted = c.vault().await;
    assert!(open(&restarted, "first").await);
    assert_eq!(values(&restarted).await, had);
    assert!(!next.exists());
}

pub(super) async fn a_database_and_a_file_from_different_times(c: Case) {
    let v = c.vault().await;
    fill(&c, &v).await;
    let had = all(&c, &v).await;
    set(&v, "first").await;
    let keep = async |name: &str| {
        for table in ["vault_entries", "vault_signing_keys", "vault_keys"] {
            c.exec(&format!(
                "CREATE TABLE {name}_{table} AS SELECT * FROM {table}"
            ))
            .await;
        }
    };
    let put = async |name: &str| {
        for table in ["vault_entries", "vault_signing_keys", "vault_keys"] {
            c.exec(&format!("DELETE FROM {table}")).await;
            c.exec(&format!("INSERT INTO {table} SELECT * FROM {name}_{table}"))
                .await;
        }
    };
    let old = std::fs::read(c.path()).unwrap();
    keep("old").await;
    assert!(change(&v, "first", "second").await.is_ok());
    let new = std::fs::read(c.path()).unwrap();
    keep("new").await;
    drop(v);

    // An old database with the new file, and the other way round: closed, no
    // file touched, and nothing can be stored or changed in that state.
    for (database, file, other) in [("old", &new, &old), ("new", &old, &new)] {
        put(database).await;
        std::fs::write(c.path(), file).unwrap();
        // The other file left where a change puts it, in a form no longer
        // private: it is not this server's to judge.
        let aside = c.path().with_file_name("vault.key.mine");
        std::fs::write(&aside, other).unwrap();
        let v = c.vault().await;
        assert_eq!(v.lock().await, Some(Lock::DifferentKey), "{database}");
        for name in ["first", "second"] {
            assert!(!open(&v, name).await);
            assert!(change(&v, name, "third").await.is_err());
        }
        let stored = v.create(new_entry(), "sk-test-other-0123", false).await;
        assert!(matches!(stored, Err(Failure::Vault(Error::Locked(_)))));
        assert_eq!(&std::fs::read(c.path()).unwrap(), file, "{database}");
        // The right file in its place opens all of it again.
        std::fs::rename(&aside, c.path()).unwrap();
        std::fs::set_permissions(c.path(), std::fs::Permissions::from_mode(0o600)).unwrap();
        let v = c.vault().await;
        let name = if database == "old" { "first" } else { "second" };
        assert!(open(&v, name).await, "{database}");
        assert_eq!(all(&c, &v).await, had);
    }
}

fn new_entry() -> NewEntry {
    new("Another", "custom", None)
}

pub(super) async fn old_copies_go_and_their_values_are_marked(c: Case) {
    let v = c.vault().await;
    fill(&c, &v).await;
    let id: Uuid = c
        .scalar("SELECT id FROM vault_entries WHERE name='Rotated'")
        .await;
    let master = std::fs::read(c.path()).unwrap();
    let folder = c.dir.path().canonicalize().unwrap();
    let copy = folder.join("update/database");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("PG_VERSION"), "17").unwrap();
    // From earlier resets, one of them loose.
    let reset = crypto::Key::random().unwrap();
    for (name, mode) in [("A", 0o600), ("B", 0o644)] {
        let path = folder.join(format!("vault.key.{name}.old"));
        std::fs::write(&path, reset.master()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    set(&v, "first").await;
    assert!(!copy.exists());
    assert!(!found(&folder, &master) && !found(&folder, reset.master()));
    // Nor the new one, which only the locked file holds.
    match &*v.key.read().await {
        Keyring::Ready(key) => assert!(!found(&folder, key.master())),
        _ => panic!("closed"),
    }
    let meta = std::fs::symlink_metadata(c.path()).unwrap();
    assert_eq!((meta.mode() & 0o7777, meta.nlink()), (0o600, 1));

    // Whoever has such a copy can read what was stored then, until it changes.
    let marked = "SELECT count(*) FROM vault_entries WHERE was_readable";
    assert_eq!(c.scalar::<i64>(marked).await, 5);
    let rotated = v.rotate(id, 2, "sk-test-since-0123", None, providers::find, false);
    assert!(rotated.await.is_ok());
    assert_eq!(c.scalar::<i64>(marked).await, 4);
    add(&v, new_entry(), "sk-test-later-0123").await;
    assert!(change(&v, "first", "second").await.is_ok());
    assert_eq!(c.scalar::<i64>(marked).await, 4);
    assert_eq!(
        c.scalar::<String>("SELECT string_agg(action||':'||remote, ',' ORDER BY id) FROM vault_events WHERE entry_id IS NULL")
            .await,
        "set:false,changed:true"
    );
}

pub(super) async fn reset_drops_its_own_readable_copies_after_commit(c: Case) {
    let v = c.vault().await;
    add(&v, new_entry(), "example value before reset").await;
    let path = c.path();
    let old = path.with_file_name("vault.key.example.old");
    std::fs::copy(&path, &old).unwrap();
    let copy = c.dir.path().join("update/database");
    std::fs::create_dir_all(&copy).unwrap();

    *v.lost.lock().unwrap() = Some(false);
    let reset = v.relock(How::Over, password("fresh"), code(), false).await;
    assert!(matches!(reset, Err(Failure::Vault(Error::Unsaved))));
    assert!(crypto::readable_file(&path) && crypto::readable_file(&old) && copy.exists());

    *v.lost.lock().unwrap() = Some(true);
    assert!(start_over(&v).await.is_none());
    assert!(!old.exists() && !copy.exists());
    assert!(values(&v).await.is_empty());
    let restarted = c.vault().await;
    assert!(open(&restarted, "fresh").await);
    assert_eq!(
        c.scalar::<Option<String>>("SELECT old_files FROM vault_keys")
            .await,
        None
    );
}

pub(super) async fn an_update_keeps_what_it_may_need(c: Case) {
    let v = c.vault().await;
    fill(&c, &v).await;
    let had = all(&c, &v).await;
    let update = c.dir.path().join("update");
    std::fs::create_dir(&update).unwrap();
    for copy in ["database", "database.new"] {
        std::fs::create_dir(update.join(copy)).unwrap();
    }
    let lock = std::fs::File::create(update.join("lock")).unwrap();
    lock.try_lock().unwrap();
    // It may still put back a database that only the old key opens.
    let refused = v.relock(How::Set, password("first"), code(), false).await;
    assert!(matches!(
        refused,
        Err(Failure::Refused(Refused::Conflict(_)))
    ));
    assert_eq!(all(&c, &v).await, had);
    lock.unlock().unwrap();
    // Cut off after the database agreed, then started by an update: its copy
    // stays, and goes with the next start.
    cut(&v, Step::Committed, How::Set, "first", code()).await;
    drop(v);
    lock.try_lock().unwrap();
    for (running, left) in [(true, true), (false, false)] {
        if !running {
            lock.unlock().unwrap();
        }
        let v = c.vault().await;
        assert!(open(&v, "first").await);
        assert_eq!(all(&c, &v).await, had);
        assert_eq!(update.join("database.new").exists(), left);
        assert_eq!(update.join("database").exists(), left);
    }
    // Later copies are none of its business.
    std::fs::create_dir(update.join("database")).unwrap();
    let v = c.vault().await;
    assert!(open(&v, "first").await);
    assert!(change(&v, "first", "second").await.is_ok());
    assert!(update.join("database").exists());
}

pub(super) async fn a_new_install_and_a_found_file(c: Case) {
    // A password before the first value.
    let v = c.vault().await;
    assert_eq!(v.state().await, State::Empty);
    assert!(!open(&v, "first").await);
    set(&v, "first").await;
    assert_eq!(v.state().await, State::Ready);
    add(&v, new_entry(), "sk-test-first-0123").await;
    let again = v.relock(How::Set, password("second"), code(), false).await;
    assert!(matches!(again, Err(Failure::Refused(Refused::Conflict(_)))));
    let id: Vec<u8> = c.scalar("SELECT key_id FROM vault_keys").await;
    drop(v);

    // An empty database beside a locked file: closed, and the password adopts
    // it. Nothing else can be made of it without the password.
    c.exec("DELETE FROM vault_entries; ").await;
    c.exec("DELETE FROM vault_keys").await;
    let v = c.vault().await;
    assert_eq!(v.lock().await, Some(Lock::Password));
    let stored = v.create(new_entry(), "sk-test-other-0123", false).await;
    assert!(matches!(
        stored,
        Err(Failure::Vault(Error::Locked(Lock::Password)))
    ));
    assert!(!open(&v, "second").await && open(&v, "first").await);
    assert_eq!(
        c.scalar::<Vec<u8>>("SELECT key_id FROM vault_keys").await,
        id
    );

    // Beside a readable key no record names, it may be another database's.
    c.exec("DELETE FROM vault_keys").await;
    std::fs::remove_file(c.path()).unwrap();
    let other = crypto::create(&c.path()).unwrap();
    let v = c.vault().await;
    let refused = v.relock(How::Set, password("first"), code(), false).await;
    assert!(matches!(
        refused,
        Err(Failure::Refused(Refused::Conflict(_)))
    ));
    assert!(found(c.dir.path(), other.master()));
}
