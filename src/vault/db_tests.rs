//! Vault paths that need PostgreSQL. One disposable cluster per test run
//! (initdb into a temporary directory, Unix socket only, no TCP listener), one
//! migrated template database and a fresh copy per case.
use super::{
    store::{Edit, Failure, NewEntry, Refused},
    *,
};
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    sync::atomic::{AtomicUsize, Ordering},
};

use crate::test_db::Cluster;

struct Case {
    db: PgPool,
    dir: tempfile::TempDir,
    project: Uuid,
    other: Uuid,
}

impl Case {
    fn path(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join("vault.key")
    }

    async fn vault(&self) -> Vault {
        Vault::open(self.db.clone(), self.path()).await.unwrap()
    }

    async fn scalar<T>(&self, sql: &str) -> T
    where
        T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
    {
        sqlx::query_scalar(sql).fetch_one(&self.db).await.unwrap()
    }

    async fn exec(&self, sql: &str) {
        sqlx::query(sql).execute(&self.db).await.unwrap();
    }
}

fn new(name: &str, kind: &str, project: Option<Uuid>) -> NewEntry {
    NewEntry {
        owner: LOCAL.to_owned(),
        name: name.to_owned(),
        provider: providers::find(kind).unwrap(),
        project,
        note: String::new(),
        expires: None,
        remind: 0,
        models: vec![],
        alias: None,
        base_url: None,
    }
}

fn compat(name: &str, alias: &str, url: &str, project: Option<Uuid>) -> NewEntry {
    NewEntry {
        alias: Some(alias.to_owned()),
        base_url: Some(url.to_owned()),
        ..new(name, "openai-compatible", project)
    }
}

async fn add(v: &Vault, entry: NewEntry, value: &str) -> Uuid {
    let made = v.create(entry, value, false).await.ok().expect("create");
    made["id"].as_str().unwrap().parse().unwrap()
}

async fn value(v: &Vault, kind: &str, alias: Option<&str>, project: Option<Uuid>) -> String {
    let found = v
        .resolve(LOCAL, kind, alias, project)
        .await
        .ok()
        .unwrap()
        .unwrap();
    found.value.expose().to_owned()
}

async fn values(v: &Vault) -> Vec<String> {
    let mut out: Vec<_> = v
        .scrub_values()
        .await
        .ok()
        .unwrap()
        .iter()
        .map(|s| s.value.expose().to_owned())
        .collect();
    out.sort();
    out
}

async fn revision(c: &Case, id: Uuid) -> i32 {
    c.scalar(&format!(
        "SELECT revision FROM vault_entries WHERE id='{id}'"
    ))
    .await
}

fn stale<T>(r: Result<T, Failure>) -> bool {
    matches!(r, Err(Failure::Refused(Refused::Stale)))
}

#[test]
fn database_paths() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("vault database tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let admin = cluster.pool("postgres").await;
        sqlx::query("CREATE DATABASE template_vault")
            .execute(&admin)
            .await
            .unwrap();
        let template = cluster.pool("template_vault").await;
        sqlx::migrate!().run(&template).await.unwrap();
        // Bare project rows are enough here; machines and environments are not.
        sqlx::query("ALTER TABLE projects DROP CONSTRAINT active_assignment")
            .execute(&template)
            .await
            .unwrap();
        // As startup does before anyone can add an entry.
        sqlx::query("INSERT INTO operators(login) VALUES ($1)")
            .bind(LOCAL)
            .execute(&template)
            .await
            .unwrap();
        template.close().await;
        // A connection the pool gave up can outlive it. A copy needs none open.
        sqlx::query("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname LIKE 'template\\_%' AND pid<>pg_backend_pid()")
            .execute(&admin)
            .await
            .unwrap();
        let mut n = 0;
        let mut case = async || {
            n += 1;
            let name = format!("case{n}");
            sqlx::query(&format!("CREATE DATABASE {name} TEMPLATE template_vault"))
                .execute(&admin)
                .await
                .unwrap();
            let db = cluster.pool(&name).await;
            let mut ids = vec![];
            for i in 0..2 {
                ids.push(
                    sqlx::query_scalar::<_, Uuid>(
                        "INSERT INTO projects(path,name,mode,dev,verify)
                         VALUES ($1,$2,'solo','true','true') RETURNING id",
                    )
                    .bind(format!("/nowhere/{name}/{i}"))
                    .bind(format!("p{i}"))
                    .fetch_one(&db)
                    .await
                    .unwrap(),
                );
            }
            Case {
                db,
                dir: tempfile::tempdir().unwrap(),
                project: ids[0],
                other: ids[1],
            }
        };
        adopts_an_existing_key(case().await).await;
        sealed_rows_without_a_key_record_lock(case().await).await;
        resolves_project_overrides_in_sql(case().await).await;
        scrubs_previous_values_inside_the_grace_window(case().await).await;
        hooks_fire_after_each_mutation(case().await).await;
        edits_are_audited_and_checked(case().await).await;
        base_url_and_scope_are_bound(case().await).await;
        concurrent_rotates_one_wins(case().await).await;
        reset_keeps_a_loose_but_valid_key(case().await).await;
        reset_failure_after_rename_stays_locked(case().await).await;
        hints_and_kinds(case().await).await;
        entries_belong_to_one_person(case().await).await;
    });
}

async fn adopts_an_existing_key(c: Case) {
    let made = crypto::create(&c.path()).unwrap();
    let before = std::fs::read(c.path()).unwrap();
    let v = c.vault().await;
    assert_eq!(v.state().await, State::Empty);
    add(&v, new("Stash", "custom", None), "sk-test-adopt-1").await;
    assert_eq!(v.state().await, State::Ready);
    let id: Vec<u8> = c.scalar("SELECT key_id FROM vault_keys").await;
    assert_eq!(id, made.id());
    assert_eq!(std::fs::read(c.path()).unwrap(), before);
    // Restarting finds the adopted key.
    assert_eq!(c.vault().await.state().await, State::Ready);
}

async fn sealed_rows_without_a_key_record_lock(c: Case) {
    let v = c.vault().await;
    let id = add(&v, new("Stash", "custom", None), "sk-test-partial-1").await;
    c.exec("DELETE FROM vault_keys").await;
    let v = c.vault().await;
    assert_eq!(v.lock().await, Some(Lock::DifferentKey));
    let refused = v.create(new("Other", "custom", None), "sk-test-partial-2", false);
    assert!(matches!(
        refused.await,
        Err(Failure::Vault(Error::Locked(Lock::DifferentKey)))
    ));
    // No key record was adopted or created on the refused write.
    assert_eq!(c.scalar::<i64>("SELECT count(*) FROM vault_keys").await, 0);
    let done = v.reset().await.ok().unwrap();
    assert!(done.kept.is_some());
    assert_eq!(v.state().await, State::Ready);
    let open = v.reveal(id, providers::find).await;
    assert!(matches!(open, Err(Failure::Vault(Error::NoValue))));
}

async fn resolves_project_overrides_in_sql(c: Case) {
    let v = c.vault().await;
    let global = add(
        &v,
        NewEntry {
            models: vec!["gpt-5".into()],
            ..new("OpenAI", "openai", None)
        },
        "sk-test-global-0123456789",
    )
    .await;
    let project = add(
        &v,
        new("OpenAI", "openai", Some(c.project)),
        "sk-test-project-012345",
    )
    .await;
    add(
        &v,
        compat("Local", "local-llm", "https://llm.example.test/v1", None),
        "sk-test-compat-0123",
    )
    .await;

    let found = v
        .resolve(LOCAL, "openai", None, Some(c.project))
        .await
        .ok()
        .unwrap()
        .unwrap();
    assert_eq!((found.id, found.project_id), (project, Some(c.project)));
    assert_eq!(found.value.expose(), "sk-test-project-012345");
    assert_eq!(found.models, ["gpt-5"]);
    assert_eq!(
        value(&v, "openai", None, None).await,
        "sk-test-global-0123456789"
    );
    assert_eq!(
        value(&v, "openai", None, Some(c.other)).await,
        "sk-test-global-0123456789"
    );
    assert!(
        v.resolve(LOCAL, "anthropic", None, Some(c.project))
            .await
            .ok()
            .unwrap()
            .is_none()
    );
    assert_eq!(
        value(&v, "openai-compatible", Some("local-llm"), None).await,
        "sk-test-compat-0123"
    );
    assert!(
        v.resolve(LOCAL, "openai-compatible", Some("other"), None)
            .await
            .ok()
            .unwrap()
            .is_none()
    );
    assert!(
        v.resolve(LOCAL, "openai-compatible", None, None)
            .await
            .ok()
            .unwrap()
            .is_none()
    );

    // touch records use without changing anything else.
    let used = format!("SELECT last_used_at IS NOT NULL FROM vault_entries WHERE id='{project}'");
    assert!(!c.scalar::<bool>(&used).await);
    v.touch(project).await.ok().unwrap();
    assert!(c.scalar::<bool>(&used).await);
    assert_eq!(revision(&c, project).await, 1);

    // After a reset both are empty; the project override then falls back to
    // the global entry as soon as that one has a value again.
    v.reset().await.ok().unwrap();
    assert!(matches!(
        v.resolve(LOCAL, "openai", None, Some(c.project)).await,
        Err(Error::NoValue)
    ));
    v.rotate(
        global,
        1,
        "sk-test-global-new-0123456",
        None,
        providers::find,
        false,
    )
    .await
    .ok()
    .unwrap();
    assert_eq!(
        value(&v, "openai", None, Some(c.project)).await,
        "sk-test-global-new-0123456"
    );
    v.rotate(
        project,
        1,
        "sk-test-project-new-012345",
        None,
        providers::find,
        false,
    )
    .await
    .ok()
    .unwrap();
    assert_eq!(
        value(&v, "openai", None, Some(c.project)).await,
        "sk-test-project-new-012345"
    );
}

async fn scrubs_previous_values_inside_the_grace_window(c: Case) {
    let v = c.vault().await;
    let id = add(
        &v,
        new("Stash", "custom", Some(c.project)),
        "sk-test-scrub-old",
    )
    .await;
    assert_eq!(values(&v).await, ["sk-test-scrub-old"]);
    v.rotate(id, 1, "sk-test-scrub-new", None, providers::find, false)
        .await
        .ok()
        .unwrap();
    // The previous value is sealed under version - 1 and still scrubbed.
    assert_eq!(values(&v).await, ["sk-test-scrub-new", "sk-test-scrub-old"]);
    c.exec(&format!(
        "UPDATE vault_entries SET previous_until=now()-interval '1 second' WHERE id='{id}'"
    ))
    .await;
    assert_eq!(values(&v).await, ["sk-test-scrub-new"]);
}

async fn hooks_fire_after_each_mutation(c: Case) {
    let v = Arc::new(c.vault().await);
    let count = Arc::new(AtomicUsize::new(0));
    // A panic while the hook list is locked poisons it; writes still work.
    let poisoner = v.clone();
    let _ = std::thread::spawn(move || {
        let _held = poisoner.hooks.lock().unwrap();
        panic!("poison the hook list");
    })
    .join();
    assert!(v.hooks.is_poisoned());
    let seen = count.clone();
    v.on_change(move || {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    let fired = || count.load(Ordering::SeqCst);
    let id = add(&v, new("Stash", "custom", None), "sk-test-hooks-1").await;
    assert_eq!(fired(), 1);
    v.rotate(id, 1, "sk-test-hooks-2", None, providers::find, false)
        .await
        .ok()
        .unwrap();
    assert_eq!(fired(), 2);
    let edit = Edit {
        note: Some("n".into()),
        ..Edit::default()
    };
    v.edit(id, 2, edit, false).await.ok().unwrap();
    assert_eq!(fired(), 3);
    v.reveal(id, providers::find).await.ok().unwrap();
    assert_eq!(fired(), 3, "reveal changes nothing");
    v.reset().await.ok().unwrap();
    assert_eq!(fired(), 4);
    v.delete(id, 2, false).await.ok().unwrap();
    assert_eq!(fired(), 5);
    // Refused writes fire nothing.
    assert!(v.delete(id, 2, false).await.is_err());
    assert_eq!(fired(), 5);
}

async fn edits_are_audited_and_checked(c: Case) {
    let v = c.vault().await;
    let a = add(&v, new("Alpha", "custom", None), "sk-test-edit-a").await;
    let b = add(&v, new("Beta", "custom", None), "sk-test-edit-b").await;
    // Same name in another scope is fine; in the same scope it is a 409.
    add(
        &v,
        new("alpha", "custom", Some(c.project)),
        "sk-test-edit-c",
    )
    .await;
    let rename = |name: &str| Edit {
        name: Some(name.to_owned()),
        ..Edit::default()
    };
    let clash = v.edit(b, 1, rename("ALPHA"), true).await.err().unwrap();
    assert_eq!(routes::failure(clash).0, axum::http::StatusCode::CONFLICT);
    assert_eq!(revision(&c, b).await, 1);
    // A stale revision is refused; the current one wins once.
    let done = v.edit(a, 1, rename("Alpha 2"), true).await.ok().unwrap();
    assert_eq!(done["revision"], 2);
    assert!(stale(v.edit(a, 1, rename("Alpha 3"), false).await));
    let stale_err = v.edit(a, 1, rename("Alpha 3"), false).await.err().unwrap();
    assert_eq!(
        routes::failure(stale_err).0,
        axum::http::StatusCode::CONFLICT
    );
    // A rotate also moves the revision, so an edit based on older data loses.
    v.rotate(a, 1, "sk-test-edit-a2", None, providers::find, false)
        .await
        .ok()
        .unwrap();
    assert!(stale(v.edit(a, 2, rename("Alpha 3"), false).await));
    assert!(matches!(
        v.edit(Uuid::new_v4(), 1, rename("x"), false).await,
        Err(Failure::Refused(Refused::Missing))
    ));
    let events: String = c
        .scalar("SELECT string_agg(action||':'||remote, ',' ORDER BY id) FROM vault_events")
        .await;
    assert_eq!(
        events,
        "create:false,create:false,create:false,edit:true,rotate:false"
    );
}

async fn base_url_and_scope_are_bound(c: Case) {
    let v = c.vault().await;
    let id = add(
        &v,
        compat("Local", "local-llm", "https://one.example.test/v1", None),
        "sk-test-url-first",
    )
    .await;
    v.rotate(id, 1, "sk-test-url-second", None, providers::find, false)
        .await
        .ok()
        .unwrap();
    c.exec(&format!(
        "UPDATE vault_entries SET check_status='ok', checked_at=now() WHERE id='{id}'"
    ))
    .await;
    // Someone with database access re-points the entry: it no longer opens.
    let row = format!("FROM vault_entries WHERE id='{id}'");
    c.exec(&format!(
        "UPDATE vault_entries SET base_url='https://evil.example.test/v1' WHERE id='{id}'"
    ))
    .await;
    let resolved = v
        .resolve(LOCAL, "openai-compatible", Some("local-llm"), None)
        .await;
    assert!(matches!(resolved, Err(Error::Unreadable)));
    assert_eq!(values(&v).await, Vec::<String>::new());
    c.exec(&format!(
        "UPDATE vault_entries SET base_url='https://one.example.test/v1' WHERE id='{id}'"
    ))
    .await;
    // An alias change through SQL fails the same way.
    c.exec(&format!(
        "UPDATE vault_entries SET alias='moved' WHERE id='{id}'"
    ))
    .await;
    assert!(matches!(
        v.resolve(LOCAL, "openai-compatible", Some("moved"), None)
            .await,
        Err(Error::Unreadable)
    ));
    c.exec(&format!(
        "UPDATE vault_entries SET alias='local-llm' WHERE id='{id}'"
    ))
    .await;

    // The edit route re-seals the current and previous value under the new URL.
    let edit = Edit {
        base_url: Some("https://two.example.test/v1".into()),
        ..Edit::default()
    };
    v.edit(id, 2, edit, false).await.ok().unwrap();
    let found = v
        .resolve(LOCAL, "openai-compatible", Some("local-llm"), None)
        .await
        .ok()
        .unwrap()
        .unwrap();
    assert_eq!(found.value.expose(), "sk-test-url-second");
    assert_eq!(
        found.base_url.as_deref(),
        Some("https://two.example.test/v1")
    );
    assert_eq!(
        values(&v).await,
        ["sk-test-url-first", "sk-test-url-second"]
    );
    assert!(
        c.scalar::<bool>(&format!(
            "SELECT check_status IS NULL AND checked_at IS NULL {row}"
        ))
        .await
    );
    assert_eq!(revision(&c, id).await, 3);
    assert_eq!(c.scalar::<i32>(&format!("SELECT version {row}")).await, 2);

    // A project entry moved to another project does not open there.
    let scoped = add(
        &v,
        new("Notes", "custom", Some(c.project)),
        "sk-test-scope-1",
    )
    .await;
    c.exec(&format!(
        "UPDATE vault_entries SET project_id='{}' WHERE id='{scoped}'",
        c.other
    ))
    .await;
    assert!(matches!(
        v.reveal(scoped, providers::find).await,
        Err(Failure::Vault(Error::Unreadable))
    ));
    c.exec(&format!(
        "UPDATE vault_entries SET project_id=NULL WHERE id='{scoped}'"
    ))
    .await;
    assert!(matches!(
        v.reveal(scoped, providers::find).await,
        Err(Failure::Vault(Error::Unreadable))
    ));
}

async fn concurrent_rotates_one_wins(c: Case) {
    let v = c.vault().await;
    let id = add(&v, new("Stash", "custom", None), "sk-test-race-0").await;
    let (a, b) = tokio::join!(
        v.rotate(id, 1, "sk-test-race-a", None, providers::find, false),
        v.rotate(id, 1, "sk-test-race-b", None, providers::find, true),
    );
    let won = [a.is_ok(), b.is_ok()];
    assert_eq!(won.iter().filter(|w| **w).count(), 1);
    let winner = if won[0] {
        "sk-test-race-a"
    } else {
        "sk-test-race-b"
    };
    assert!(stale(if won[0] { b } else { a }));
    assert_eq!(
        v.reveal(id, providers::find).await.ok().unwrap().expose(),
        winner
    );
    assert_eq!(
        c.scalar::<i64>("SELECT count(*) FROM vault_events WHERE action='rotate'")
            .await,
        1
    );
}

async fn reset_keeps_a_loose_but_valid_key(c: Case) {
    let v = c.vault().await;
    let id = add(&v, new("Stash", "custom", None), "sk-test-loose-0").await;
    let path = c.path();
    let old = std::fs::read(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let v = c.vault().await;
    assert_eq!(v.lock().await, Some(Lock::NotPrivate));
    let kept = v.reset().await.ok().unwrap().kept.unwrap();
    assert!(
        kept.starts_with("vault.key.") && kept.ends_with("Z.old"),
        "{kept}"
    );
    let kept = path.with_file_name(kept);
    assert_eq!(std::fs::read(&kept).unwrap(), old);
    let meta = std::fs::symlink_metadata(&kept).unwrap();
    assert_eq!((meta.mode() & 0o7777, meta.nlink()), (0o600, 1));
    let meta = std::fs::symlink_metadata(&path).unwrap();
    assert_eq!((meta.mode() & 0o7777, meta.nlink()), (0o600, 1));
    assert_ne!(std::fs::read(&path).unwrap(), old);
    assert_eq!(v.state().await, State::Ready);
    let hint: Option<String> = c
        .scalar(&format!("SELECT hint FROM vault_entries WHERE id='{id}'"))
        .await;
    assert!(hint.is_none());
    // The kept key is the old one and could be restored by hand.
    assert!(crypto::load(&kept).is_ok());
}

async fn reset_failure_after_rename_stays_locked(c: Case) {
    let v = c.vault().await;
    let id = add(&v, new("Stash", "custom", None), "sk-test-sync-0").await;
    let path = c.path();
    let old = std::fs::read(&path).unwrap();
    let old_id: Vec<u8> = c.scalar("SELECT key_id FROM vault_keys").await;
    *crypto::FAIL_SYNC.lock().unwrap() = Some(path.clone());
    let failed = v.reset().await;
    *crypto::FAIL_SYNC.lock().unwrap() = None;
    assert!(matches!(failed, Err(Failure::Vault(Error::Reset))));
    // The new key is on disk, the database still names the old one, and the
    // process does not keep sealing with a key that is gone from disk.
    assert_eq!(v.lock().await, Some(Lock::DifferentKey));
    assert_ne!(std::fs::read(&path).unwrap(), old);
    assert_eq!(
        c.scalar::<Vec<u8>>("SELECT key_id FROM vault_keys").await,
        old_id
    );
    assert_eq!(
        c.scalar::<i64>("SELECT count(*) FROM vault_entries WHERE sealed IS NOT NULL")
            .await,
        1
    );
    assert!(matches!(
        v.create(new("Other", "custom", None), "sk-test-sync-1", false)
            .await,
        Err(Failure::Vault(Error::Locked(Lock::DifferentKey)))
    ));
    // A restart reads the same state from disk, and the kept file restores it.
    assert_eq!(c.vault().await.lock().await, Some(Lock::DifferentKey));
    let kept = std::fs::read_dir(c.dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .find(|e| e.file_name().to_string_lossy().ends_with(".old"))
        .unwrap()
        .path();
    std::fs::rename(&kept, &path).unwrap();
    let v = c.vault().await;
    assert_eq!(v.state().await, State::Ready);
    assert_eq!(
        v.reveal(id, providers::find).await.ok().unwrap().expose(),
        "sk-test-sync-0"
    );
}

async fn hints_and_kinds(c: Case) {
    let v = c.vault().await;
    let short = v.create(new("Short", "openai", None), "sk-test-12345", false);
    assert!(short.await.ok().unwrap()["hint"].is_null());
    let long = v.create(
        new("Long", "anthropic", None),
        "sk-test-0123456789wxyz",
        false,
    );
    assert_eq!(long.await.ok().unwrap()["hint"], "wxyz");
    // Several Cloudflare tokens per scope; integrated kinds stay one per scope.
    add(&v, new("CF one", "cloudflare", None), "cf-test-one-0123").await;
    add(&v, new("CF two", "cloudflare", None), "cf-test-two-0123").await;
    let again = v.create(new("OpenAI 2", "openai", None), "sk-test-dup-0123", false);
    assert_eq!(
        routes::failure(again.await.err().unwrap()).0,
        axum::http::StatusCode::CONFLICT
    );
    // The schema refuses a stray alias or base URL, a hint on a stash kind and
    // a version below one.
    for bad in [
        "UPDATE vault_entries SET alias='x' WHERE kind='cloudflare'",
        "UPDATE vault_entries SET base_url='https://x.test' WHERE kind='cloudflare'",
        "UPDATE vault_entries SET hint='abcd' WHERE kind='cloudflare'",
        "UPDATE vault_entries SET version=0 WHERE kind='openai'",
        "UPDATE vault_entries SET revision=0 WHERE kind='openai'",
    ] {
        assert!(sqlx::query(bad).execute(&c.db).await.is_err(), "{bad}");
    }
    assert!(
        sqlx::query("INSERT INTO vault_events(entry_id,action,remote) VALUES (NULL,'edit',false),(NULL,'test',true)")
            .execute(&c.db)
            .await
            .is_ok()
    );
}

async fn entries_belong_to_one_person(c: Case) {
    const ONE: &str = "one@example.com";
    const TWO: &str = "two@example.com";
    let v = c.vault().await;
    c.exec(&format!(
        "INSERT INTO operators(login) VALUES ('{ONE}'),('{TWO}')"
    ))
    .await;
    for (login, project) in [(ONE, c.project), (TWO, c.project), (TWO, c.other)] {
        c.exec(&format!(
            "INSERT INTO members(project_id,login,role) VALUES ('{project}','{login}','user')"
        ))
        .await;
    }
    let by = |login: &str, entry: NewEntry| NewEntry {
        owner: login.to_owned(),
        ..entry
    };
    // The same kind and name, once per person.
    add(&v, new("OpenAI", "openai", None), "sk-test-of-owner").await;
    let one = add(
        &v,
        by(ONE, new("OpenAI", "openai", None)),
        "sk-test-of-one-1",
    )
    .await;
    let resolve = async |login: &str, project: Option<Uuid>| {
        let found = v.resolve(login, "openai", None, project).await;
        found
            .ok()
            .unwrap()
            .map(|r| (r.value.expose().to_owned(), r.member))
    };
    let mine = |value: &str| Some((value.to_owned(), true));
    let p = Some(c.project);
    assert_eq!(
        resolve(LOCAL, p).await,
        Some(("sk-test-of-owner".into(), false))
    );
    assert_eq!(resolve(ONE, p).await, mine("sk-test-of-one-1"));
    // Without a key of their own there is none, and none where they are no
    // member.
    assert_eq!(resolve(TWO, p).await, None);
    assert_eq!(resolve(ONE, Some(c.other)).await, None);
    add(&v, by(ONE, new("Here", "openai", p)), "sk-test-of-one-2").await;
    assert_eq!(resolve(ONE, p).await, mine("sk-test-of-one-2"));
    assert_eq!(resolve(ONE, None).await, mine("sk-test-of-one-1"));
    // Lists show the caller's entries; redaction knows everyone's values.
    for (login, count) in [(LOCAL, 1), (ONE, 1), (TWO, 0)] {
        assert_eq!(v.list(login, None).await.unwrap().len(), count, "{login}");
    }
    assert_eq!(
        values(&v).await,
        ["sk-test-of-one-1", "sk-test-of-one-2", "sk-test-of-owner"]
    );
    // Removed from their last project: the entries stay, unusable.
    c.exec(&format!("DELETE FROM members WHERE login='{ONE}'"))
        .await;
    assert_eq!(resolve(ONE, p).await, None);
    assert_eq!(resolve(ONE, None).await, None);
    assert_eq!(values(&v).await.len(), 3);
    // An entry cannot be handed over by editing its row, and a member keeps
    // provider and search keys only.
    c.exec(&format!(
        "UPDATE vault_entries SET owner_login='{TWO}' WHERE id='{one}'"
    ))
    .await;
    let moved = v.resolve(TWO, "openai", None, None).await;
    assert!(matches!(moved, Err(Error::Unreadable)));
    for kind in ["github", "custom", "cloudflare", "typesafe"] {
        let entry = by(TWO, new("Other", kind, None));
        assert!(
            v.create(entry, "sk-test-not-yours", false).await.is_err(),
            "{kind}"
        );
    }
}
