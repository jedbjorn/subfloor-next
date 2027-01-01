//! The server's loops. Each does its work, then waits for the stop, for its
//! own wake, for news of its own kind (`changes::About`) or for the time it
//! named itself. Nothing is asked of the database while nothing happens: the
//! slow timer (`REST`) only catches what nobody announced.
use crate::{App, Change, changes::About, github::watch::secs};
use anyhow::{Result, anyhow};
use futures_util::{FutureExt, future::BoxFuture};
use std::{collections::HashMap, future::pending, panic::AssertUnwindSafe};
use tokio::{
    sync::{
        Notify,
        broadcast::{
            Receiver,
            error::{RecvError, TryRecvError as Nothing},
        },
        watch,
    },
    time::{Duration, Instant, sleep},
};
use uuid::Uuid;

/// Look again at once.
pub(crate) const AGAIN: Duration = Duration::ZERO;
/// Nothing is open: the next look without news.
pub(crate) const REST: Duration = Duration::from_secs(30);
/// Something is open that no news tells of, such as free memory.
pub(crate) const SOON: Duration = Duration::from_secs(3);

/// For what counts in minutes. A scratch server's is shorter.
pub(crate) fn minute() -> Duration {
    Duration::from_secs_f64(secs(60.0))
}

/// What a look gets to end by itself when the server stops.
const GRACE: Duration = Duration::from_secs(5);

/// Seconds to wait after this many failures in a row: `first`, then twice as
/// long each time, at most `cap`. None once it was tried `tries` times again:
/// then whoever waits for it is told. Without `tries` it goes on at the
/// longest wait, for what nobody may give up, such as a person's own words.
pub(crate) fn backoff(failures: i32, first: f64, cap: f64, tries: Option<i32>) -> Option<f64> {
    let doubled = first * 2f64.powi(failures.clamp(1, 32) - 1);
    tries
        .is_none_or(|tries| failures <= tries)
        .then(|| doubled.min(cap))
}

/// The same waits as a list, for a query that counts the failures in its row.
pub(crate) fn waits(first: f64, cap: f64) -> Vec<f64> {
    let mut all: Vec<f64> = (1..)
        .map_while(|n| backoff(n, first, cap, None))
        .take_while(|wait| *wait < cap)
        .collect();
    all.push(cap);
    all
}

/// What failed and waits for its next try, for what has no row to count in.
/// After a restart it is tried at once.
#[derive(Default)]
pub(crate) struct Later(HashMap<Uuid, (Instant, i32)>);

impl Later {
    /// It failed once more. False once that was often enough.
    pub(crate) fn failed(&mut self, id: Uuid, first: f64, cap: f64, tries: Option<i32>) -> bool {
        let (next, failures) = self.0.entry(id).or_insert((Instant::now(), 0));
        *failures += 1;
        let Some(wait) = backoff(*failures, first, cap, tries) else {
            self.0.remove(&id);
            return false;
        };
        *next = Instant::now() + Duration::from_secs_f64(wait);
        true
    }

    pub(crate) fn done(&mut self, id: Uuid) {
        self.0.remove(&id);
    }

    pub(crate) fn any(&self) -> bool {
        self.0.values().any(|(next, _)| *next > Instant::now())
    }

    pub(crate) fn waits(&self, id: Uuid) -> bool {
        self.0
            .get(&id)
            .is_some_and(|(next, _)| *next > Instant::now())
    }
}

/// How long until a stored time, given in seconds from now: at most `REST`,
/// and not before `least`, for what is due and cannot go on yet.
pub(crate) fn until(seconds: Option<f64>, least: Duration) -> Duration {
    let seconds = seconds.map_or(f64::MAX, |s| s.max(least.as_secs_f64()));
    Duration::from_secs_f64(seconds.min(REST.as_secs_f64()))
}

/// Take what was said since the last time. Whether any of it, or something
/// missed, is what `own` asks for.
pub(crate) fn told(news: &mut Receiver<Change>, own: impl Fn(&Change) -> bool) -> bool {
    let mut any = false;
    loop {
        match news.try_recv() {
            Ok(change) => any |= own(&change),
            Err(Nothing::Lagged(_)) => any = true,
            Err(Nothing::Empty | Nothing::Closed) => return any,
        }
    }
}

/// What a loop is called when it says that it could not work, and what wakes
/// it.
pub(crate) struct On<'l> {
    pub name: &'l str,
    /// The kinds of news it looks again for. Without any, none wakes it.
    pub hears: &'l [About],
    pub wake: Option<&'l Notify>,
}

/// Run `pass` until the stop. It says how long to wait for the next look and
/// keeps `state` from one to the next, which comes back at the end. One that
/// fails, or breaks off, is said and tried again: no loop ends before the
/// server does, and none ends it.
pub(crate) async fn run_loop<S>(
    app: &App,
    mut stop: watch::Receiver<bool>,
    On { name, hears, wake }: On<'_>,
    mut state: S,
    mut pass: impl for<'a> FnMut(
        &'a App,
        &'a mut watch::Receiver<bool>,
        &'a mut S,
    ) -> BoxFuture<'a, Result<Duration>>,
) -> S {
    let mut stopping = stop.clone();
    let mut news = app.events.subscribe();
    let mut failures = 0;
    while !*stop.borrow_and_update() {
        // What was said up to now is read by this one look.
        told(&mut news, |_| false);
        let look = AssertUnwindSafe(pass(app, &mut stopping, &mut state));
        // One that hangs, on the network say, does not hold the stop for long.
        let mut ending = stop.clone();
        let late = async {
            let _ = ending.wait_for(|stop| *stop).await;
            sleep(GRACE).await;
        };
        let done = tokio::select! {
            biased;
            done = look.catch_unwind() => done,
            () = late => break,
        };
        let wait = match done.unwrap_or_else(|_| Err(anyhow!("it broke off"))) {
            Ok(wait) => {
                failures = 0;
                wait
            }
            Err(e) => {
                failures += 1;
                eprintln!("{name}: {e:#}. It is tried again.");
                let wait = backoff(failures, secs(3.0), REST.as_secs_f64(), None);
                wait.map_or(REST, Duration::from_secs_f64)
            }
        };
        if wait.is_zero() {
            tokio::task::yield_now().await;
            continue;
        }
        let woken = async {
            match wake {
                Some(wake) => wake.notified().await,
                None => pending().await,
            }
        };
        let heard = async {
            // News that names no kind may be anything, but not for a loop
            // that asked for none.
            if hears.is_empty() {
                return pending().await;
            }
            loop {
                match news.recv().await {
                    Ok(change) if !change.touches(hears) => {}
                    Err(RecvError::Closed) => pending().await,
                    _ => break,
                }
            }
        };
        tokio::select! {
            _ = stop.changed() => {}
            () = woken => {}
            () = heard => {}
            () = sleep(wait) => {}
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::What;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn a_wait_doubles_to_its_cap_and_ends() {
        let waits = |tries| (1..=5).map_while(move |n| backoff(n, 15.0, 100.0, tries));
        assert_eq!(waits(None).collect::<Vec<_>>(), [15., 30., 60., 100., 100.]);
        assert_eq!(waits(Some(2)).collect::<Vec<_>>(), [15., 30.]);
        assert_eq!(super::waits(15.0, 100.0), [15., 30., 60., 100.]);
        assert_eq!(super::waits(15.0, 60.0), [15., 30., 60.]);
        let (mut later, id) = (Later::default(), Uuid::nil());
        assert!(later.failed(id, 15.0, 60.0, Some(1)) && later.waits(id));
        assert!(!later.failed(id, 15.0, 60.0, Some(1)) && !later.waits(id));
        assert_eq!(until(None, SOON), REST);
        assert_eq!(until(Some(-5.0), SOON), SOON);
        assert_eq!(until(Some(90.0), SOON), REST);
    }

    #[tokio::test(start_paused = true)]
    async fn a_loop_hears_its_own_and_outlives_what_breaks() {
        let db = sqlx::PgPool::connect_lazy("postgres:///nowhere").unwrap();
        let app = crate::test_db::app(db);
        let wake = Notify::const_new();
        let (stop, stopping) = watch::channel(false);
        let looks = AtomicU32::new(0);
        let at = || looks.load(Ordering::Relaxed);
        let on = On {
            name: "Tests",
            hears: &[About::Research],
            wake: Some(&wake),
        };
        let work = run_loop(&app, stopping, on, &looks, |_, _, looks| {
            Box::pin(async {
                match looks.fetch_add(1, Ordering::Relaxed) {
                    0 => panic!("example"),
                    1 => Err(anyhow!("example")),
                    2 => Ok(AGAIN),
                    _ => Ok(REST),
                }
            })
        });
        let told = async {
            sleep(Duration::from_millis(3100)).await;
            assert_eq!(at(), 2);
            sleep(Duration::from_secs(6)).await;
            assert_eq!(at(), 4);
            // Not its kind.
            app.changed_in(What::about(About::Decisions));
            sleep(Duration::from_millis(10)).await;
            assert_eq!(at(), 4);
            // Many at once are one look; one that says nothing may be anything.
            for _ in 0..300 {
                app.changed_in(What::about(About::Research));
            }
            sleep(Duration::from_millis(10)).await;
            assert_eq!(at(), 5);
            app.private_changed("local");
            sleep(Duration::from_millis(10)).await;
            assert_eq!(at(), 6);
            wake.notify_one();
            sleep(Duration::from_millis(10)).await;
            assert_eq!(at(), 7);
            sleep(REST).await;
            assert_eq!(at(), 8);
            stop.send_replace(true);
        };
        tokio::join!(work, told);
    }
}
