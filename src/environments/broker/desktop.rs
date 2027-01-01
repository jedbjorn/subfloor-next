//! A Windows machine's desktop for a lead turn. The machine runs
//! dos-win-mcp (`runner/components.json`), which already has the tools: this
//! only carries calls to it over SSH, as its own `attach` command expects,
//! and its answers back. What the tools are called and take is read from the
//! installed version, never repeated here.
//!
//! A desktop has one mouse and one keyboard, so one run holds it at a time:
//! from its first call until its turn ends or it leaves the desktop alone.
use super::{
    Grant, State, UNAVAILABLE, Usable, WATCH, WindowsReservation, connect, finish, listing, no,
    windows_reservation, yes,
};
use crate::{
    environments::boxes::{exclusion, lease},
    relay::{self, Relay},
    research::tool::Reply,
    runner::dev::{Target, withdrawn},
    vault::detect,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::OnceCell;
use uuid::Uuid;

pub(crate) const DESKTOP: &str = "windows_desktop";
pub(super) const FIELDS: &str =
    "Send machine, and tool with its args. Leave tool out to read what the tools take.";
/// dos-win-mcp's command for an app that talks to it over SSH.
const ATTACH: &str = "dos-win-mcp attach";
/// Its service may have to start first.
const START: Duration = Duration::from_secs(90);
/// The longest call, as for `machine_output`.
const CALL: Duration = Duration::from_secs(super::MAX_WAIT);
/// An unused desktop goes back after this, so another run can have it and
/// an update can replace the program.
const IDLE: Duration = Duration::from_secs(300);
/// Which run holds each machine's desktop.
static HELD: LazyLock<Mutex<HashMap<Uuid, Uuid>>> = LazyLock::new(Mutex::default);

pub(super) struct Hold(Uuid);
impl Hold {
    fn take(machine: Uuid, run: Uuid) -> Option<Self> {
        let mut held = HELD.lock().unwrap();
        if held.contains_key(&machine) {
            return None;
        }
        held.insert(machine, run);
        Some(Self(machine))
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        HELD.lock().unwrap().remove(&self.0);
    }
}

/// An open connection to one desktop. Dropping it closes it.
pub(super) struct Session {
    relay: Relay,
    /// The owner's connection it runs over, unless set up by hand.
    granted: Option<Target>,
    used: Instant,
    _hold: Hold,
    _check: Option<exclusion::Check>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    args: Option<serde_json::Map<String, Value>>,
}

fn windows(all: Vec<Usable>) -> Vec<Usable> {
    all.into_iter()
        .filter(|m| m.machine.platform == "windows")
        .collect()
}

pub(super) async fn call(grant: &Grant, state: &Arc<Mutex<State>>, args: Value) -> Reply {
    let Ok(args) = serde_json::from_value::<Args>(args) else {
        return no(FIELDS);
    };
    let Ok(all) = grant.machines().await else {
        return no(UNAVAILABLE);
    };
    if all.is_empty() {
        return no(super::ENDED);
    }
    let mut all = windows(all);
    let name = args.machine.unwrap_or_default();
    let name = name.trim();
    let at = match all.iter().position(|m| m.name.eq_ignore_ascii_case(name)) {
        Some(at) => at,
        // The only one there is needs no name.
        None if name.is_empty() && all.len() == 1 => 0,
        None if all.is_empty() => return no("This project has no Windows machine now."),
        None => return no(format!("Name a Windows machine. {}", listing(&all))),
    };
    let target = all.swap_remove(at);
    let (name, machine) = (target.name.clone(), target.machine.id);
    let tool = args.tool.unwrap_or_default();
    let fields = Value::Object(args.args.unwrap_or_default());
    // What changes something there is on record, like a command.
    let record = if matches!(tool.as_str(), "" | "observe" | "wait") {
        None
    } else {
        let what = format!("{DESKTOP} {tool} {fields}");
        let what = &what[..what.floor_char_boundary(super::MAX_COMMAND)];
        match grant.record(&name, machine, what).await {
            Ok(id) => Some(id),
            Err(_) => return no(UNAVAILABLE),
        }
    };
    let close = async |state: &str| {
        if let Some(id) = record {
            finish(&grant.app, id, state, None).await;
        }
    };
    let home = &grant.app.cfg.state;
    let pool = match windows_reservation(grant, state, &target).await {
        Ok(pool) => pool,
        Err(why) => {
            close("refused").await;
            return no(why);
        }
    };
    // Calls can share their turn's reservation. Desktop input is still serial.
    let _desktop = match pool.as_ref().and_then(|pool| pool.get()) {
        Some(reservation) => Some(reservation.desktop.lock().await),
        None => None,
    };
    let using_loan = target.uses_loan();
    let _using = if using_loan {
        Some(lease::using(machine).await)
    } else {
        None
    };
    // Out of the turn's state while in use: a dropped call closes it.
    let open = state.lock().unwrap().desktops.remove(&machine);
    // One that may not go on closes here, before another is opened.
    let open = open.filter(|session| {
        !target.test_box
            && !target.paused
            && !target.setup
            && session.granted.as_ref().is_none_or(|t| t.granted(home))
    });
    // Reusing a paired desktop skips connect(). Do not let an open
    // session outlive a tag change or an inventory transition.
    if open.is_some()
        && (target.machine.preflight(home).await.is_err() || !grant.still(&target).await)
    {
        close("refused").await;
        return no(UNAVAILABLE);
    }
    let mut session = match open {
        Some(session) => session,
        None => match start(grant, &target, pool.as_deref()).await {
            Ok(session) => session,
            Err(why) => {
                close("refused").await;
                return no(why);
            }
        },
    };
    let granted = session.granted.clone();
    let work = async {
        if tool.is_empty() {
            return session.relay.ask("tools/list", json!({})).await;
        }
        let params = json!({"name":tool,"arguments":fields});
        session.relay.ask("tools/call", params).await
    };
    let revoked = async {
        loop {
            tokio::time::sleep(WATCH).await;
            if !grant.still(&target).await {
                break;
            }
        }
    };
    let answer = tokio::select! {
        answer = tokio::time::timeout(CALL, work) => answer,
        () = async {
            tokio::select! {
                () = revoked => {}
                () = withdrawn(granted.as_ref(), home) => {}
            }
        } => {
            if using_loan {
                grant.caller().unseen(machine).await;
            }
            close("stopped").await;
            return no(format!("Stopped: this run may no longer use {name}."));
        }
    };
    let value = match answer {
        Ok(Ok(value)) => value,
        failed => {
            if using_loan {
                grant.caller().unseen(machine).await;
            }
            close("lost").await;
            let why = match failed {
                Ok(Err(e)) => format!("{e}."),
                _ => "It took too long.".into(),
            };
            return no(format!(
                "The desktop of {name} did not answer. {why} Look at it again before you repeat an input."
            ));
        }
    };
    close("exited").await;
    if !target.test_box {
        keep(state, machine, session);
    }
    if tool.is_empty() {
        return yes(relay::manual(&value));
    }
    relay::result(&value, |text| {
        detect::seen(
            detect::At::new("machine output", detect::Direction::Command)
                .scope(grant.scope())
                .detail(name.clone()),
            text,
        );
    })
}

/// Hold the desktop and connect. Err is the agent's answer.
async fn start(
    grant: &Grant,
    target: &Usable,
    pool: Option<&OnceCell<WindowsReservation>>,
) -> Result<Session, String> {
    let name = &target.name;
    let Some(hold) = Hold::take(target.machine.id, grant.run) else {
        return Err(format!(
            "Another run is using the desktop of {name}. Do something else first, then try again."
        ));
    };
    let granted = (!target.uses_loan())
        .then(|| target.machine.granted(&grant.app.cfg.state))
        .flatten();
    let (mut cmd, _, _check) = connect(grant, target, String::new(), pool).await?;
    cmd.arg(ATTACH);
    match tokio::time::timeout(START, Relay::open(&mut cmd)).await {
        Ok(Ok(relay)) => Ok(Session {
            relay,
            granted,
            used: Instant::now(),
            _hold: hold,
            _check,
        }),
        Ok(Err(e)) => Err(format!("Desktop control on {name} did not start. {e}")),
        Err(_) => Err(format!("Desktop control on {name} did not start in time.")),
    }
}

/// Keep an open session for the next call and close it once it is idle.
fn keep(state: &Arc<Mutex<State>>, machine: Uuid, mut session: Session) {
    session.used = Instant::now();
    state.lock().unwrap().desktops.insert(machine, session);
    let state = Arc::downgrade(state);
    tokio::spawn(async move {
        tokio::time::sleep(IDLE).await;
        let Some(state) = state.upgrade() else { return };
        let mut state = state.lock().unwrap();
        if state
            .desktops
            .get(&machine)
            .is_some_and(|s| s.used.elapsed() >= IDLE)
        {
            state.desktops.remove(&machine);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_run_holds_a_desktop() {
        let machine = Uuid::new_v4();
        let hold = Hold::take(machine, Uuid::new_v4()).unwrap();
        assert!(Hold::take(machine, Uuid::new_v4()).is_none());
        drop(hold);
        assert!(Hold::take(machine, Uuid::new_v4()).is_some());
    }
}
