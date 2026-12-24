//! A new usage reading when someone opens a chat or picks a role and the last
//! one is a few minutes old: a limit can be reached outside Subfloor. Codex
//! and Claude Code tell their plan's usage without a model turn. OpenCode has
//! no such reading. It runs in the background, one at a time per person and
//! provider, on that person's own sign-in. A failed one leaves the stored
//! reading, and is tried again only by opening something later.
use super::reserve;
use crate::{App, connections};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Semaphore, watch},
    time::timeout,
};

/// Seconds after which a reading is taken again.
fn old() -> f64 {
    crate::scheduler::memory::test_override("SF_USAGE_AGE")
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(180.)
}

struct Reading {
    tried: Instant,
    /// Whether it worked, once it ended.
    ended: watch::Receiver<Option<bool>>,
}

impl Reading {
    fn running(&self) -> bool {
        self.ended.borrow().is_none() && self.ended.has_changed().is_ok()
    }
}

type Key = (String, &'static str);
static READINGS: LazyLock<Mutex<HashMap<Key, Reading>>> = LazyLock::new(Mutex::default);

/// Take a new reading unless the last one, or the last try, is recent.
pub(super) async fn want(app: &App, login: &str, provider: &'static str) -> sqlx::Result<()> {
    let old = old();
    if reserve::read_within(app, login, provider, old).await? {
        return Ok(());
    }
    let (end, ended) = watch::channel(None);
    {
        let mut readings = READINGS.lock().unwrap();
        let key = (login.to_owned(), provider);
        if readings
            .get(&key)
            .is_some_and(|r| r.running() || r.tried.elapsed().as_secs_f64() < old)
        {
            return Ok(());
        }
        let tried = Instant::now();
        readings.insert(key, Reading { tried, ended });
    }
    let (app, login) = (app.clone(), login.to_owned());
    tokio::spawn(async move {
        let worked = read(&app, &login, provider).await;
        end.send_replace(Some(worked));
        if worked {
            app.private_changed(&login);
        }
    });
    Ok(())
}

/// Wait a little for a reading that is under way. True when it gave a new
/// one. A turn never waits longer than its own reading would take.
pub(super) async fn joined(login: &str, provider: &str) -> bool {
    let running = {
        let readings = READINGS.lock().unwrap();
        readings
            .iter()
            .find(|((l, p), r)| l == login && *p == provider && r.running())
            .map(|(_, r)| r.ended.clone())
    };
    match running {
        Some(mut ended) => timeout(Duration::from_secs(10), ended.wait_for(Option::is_some))
            .await
            .is_ok_and(|end| end.is_ok_and(|worked| *worked == Some(true))),
        None => false,
    }
}

async fn read(app: &App, login: &str, provider: &str) -> bool {
    let Ok(home) = connections::profile(app, login).await else {
        return false;
    };
    let home = home.as_deref();
    // Signed out, as the last check found: there is nothing to read.
    if connections::last_status(provider, home).is_some_and(|s| s != "connected") {
        return false;
    }
    if provider == "codex" {
        return reserve::refresh(app, login, home, None).await.is_ok();
    }
    static CLAUDE: Semaphore = Semaphore::const_new(1);
    let _one = CLAUDE.acquire().await;
    matches!(reserve::read_claude(app, login, home).await, Ok(true))
}
