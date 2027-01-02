//! A Windows machine's desktop for a lead turn. The machine runs
//! dos-win-mcp (`runner/components.json`), which already has the tools: this
//! only carries calls to it over SSH, as its own `attach` command expects,
//! and its answers back. What the tools are called and take is read from the
//! installed version, never repeated here.
//!
//! A desktop has one mouse and one keyboard, so one run holds it at a time:
//! from its first call until its turn ends or it leaves the desktop alone.
use super::{Grant, State, UNAVAILABLE, Usable, WATCH, connect, finish, listing, no, yes};
use crate::{
    environments::boxes::exclusion,
    relay::{self, Relay},
    research::tool::Reply,
    runner::dev::{Machine, Target, withdrawn},
    vault::detect,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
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
    device: Machine,
    /// The owner's connection it runs over, unless set up by hand.
    granted: Option<Target>,
    used: Instant,
    _hold: Hold,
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

pub(super) async fn call(grant: &Grant, state: &Arc<Mutex<State>>, alive: tokio::sync::watch::Receiver<()>, args: Value) -> Reply {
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
        None if all.is_empty() => return no("No Windows machine is available here now."),
        None => return no(format!("Name a Windows machine. {}", listing(grant, &all))),
    };
    let target = match grant.checkout(all.swap_remove(at), state, alive).await {
        Ok(super::Checkout::Ready(target)) => target,
        Ok(super::Checkout::Waiting(reply)) => return yes(crate::vault::scrub::scrub_owned(reply.to_string())),
        Err(why) => return no(why),
    };
    let (name, machine) = (target.name.clone(), target.machine.id);
    let _using = if target.test_box {
        Some(crate::environments::boxes::lease::using(machine).await)
    } else {
        None
    };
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
    // Out of the turn's state while in use: a dropped call closes it.
    let open = state.lock().unwrap().desktops.remove(&machine);
    // One that may not go on closes here, before another is opened.
    let open = open.filter(|session| {
        !target.paused && !target.setup && session.granted.as_ref().is_none_or(|t| t.granted(home))
    });
    // Keep the keyboard and mouse for the turn, but allow checks and
    // commands between desktop calls.
    let ready = async {
        if let Some(session) = open {
            let held = super::reserve_for_work(grant, &target, session.device.id, false).await?;
            if session.device.preflight(home).await.is_err() || !grant.still(&target).await {
                return Err(UNAVAILABLE.into());
            }
            Ok((session, Some(held)))
        } else {
            start(grant, &target).await
        }
    };
    let (mut session, _check) = match ready.await {
        Ok(open) => open,
        Err(why) => {
            close("refused").await;
            return no(detect::box_output(&why));
        }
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
            close("stopped").await;
            return no(format!("Stopped: this run may no longer use {name}."));
        }
    };
    let value = match answer {
        Ok(Ok(value)) => value,
        failed => {
            close("lost").await;
            let why = match failed {
                Ok(Err(e)) => format!("{}.", detect::box_output(&e.to_string())),
                _ => "It took too long.".into(),
            };
            return no(format!(
                "The desktop of {name} did not answer. {why} Look at it again before you repeat an input."
            ));
        }
    };
    close("exited").await;
    keep(state, machine, session);
    if tool.is_empty() {
        return yes(detect::box_output(&relay::manual(&value)));
    }
    let mut reply = relay::result(&value, |text| {
        detect::seen(
            detect::At::new("machine output", detect::Direction::Command)
                .scope(grant.scope())
                .detail(name.clone()),
            text,
        );
    });
    reply.text = detect::box_output(&reply.text);
    reply
}

/// Hold the desktop and connect. Err is the agent's answer.
async fn start(
    grant: &Grant,
    target: &Usable,
) -> Result<(Session, Option<exclusion::Check>), String> {
    let name = &target.name;
    let hold = exclusion::brief(|| async {
        grant.reservable(target).await?;
        Hold::take(target.machine.id, grant.run)
            .ok_or_else(|| crate::runner::dev::MachineBusy("Another run is using this desktop.").into())
    }).await.map_err(|e| e.to_string())?;
    let (mut cmd, _, check, device) = connect(grant, target, String::new()).await?;
    let granted = device.granted(&grant.app.cfg.state);
    cmd.arg(ATTACH);
    match tokio::time::timeout(START, Relay::open(&mut cmd)).await {
        Ok(Ok(relay)) => Ok((
            Session {
                relay,
                device,
                granted,
                used: Instant::now(),
                _hold: hold,
            },
            check,
        )),
        Ok(Err(e)) => Err(format!("Desktop control on {name} did not start. {e}")),
        Err(_) => Err(format!("Desktop control on {name} did not start in time.")),
    }
}

/// Check our own disposable window through the same relay as the agent.
pub(crate) async fn prove_pool_desktop(app: &crate::App, machine: &Machine, version: &str) -> sqlx::Result<()> {
    let candidate = sqlx::query_scalar::<_, Uuid>(
        "SELECT b.machine_id FROM test_boxes b JOIN box_pool p USING(machine_id)
         WHERE b.live AND b.platform='windows' AND NOT p.paused
           AND (b.machine_id=$1 OR EXISTS(SELECT FROM box_aliases a WHERE a.machine_id=$1 AND a.box_id=b.machine_id))
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
           AND NOT EXISTS(SELECT FROM box_desktop_proofs d WHERE d.machine_id=b.machine_id AND d.version=$2
              AND (d.ready OR d.checked_at>now()-interval '10 minutes'))",
    ).bind(machine.id).bind(version).fetch_optional(&app.db).await?;
    let Some(box_id) = candidate else { return Ok(()); };
    let Some(_hold) = Hold::take(box_id, Uuid::nil()) else { return Ok(()); };
    const SOURCE: &str = include_str!("desktop-proof.py");
    let path = &app.cfg.state;
    let Ok(reservation) = machine.checking(&app.db).await else { return Ok(()); };
    let connection = machine.connect(path).await;
    // The desktop owns only its own session after the connection check.
    // Scripts can proceed even when this relay is slow or unavailable.
    drop(reservation);
    let granted = machine.granted(path);
    let proof = async {
        let mut cmd = connection?;
        cmd.arg(ATTACH);
        let mut relay = Relay::open(&mut cmd).await?;
        let click = relay.ask("tools/call", json!({
            "name":"execute_script","arguments":{"source":SOURCE}
        })).await?;
        let click = relay::result(&click, |_| {});
        if !click.ok || !click.text.contains("desktop click confirmed") {
            return Ok::<_, anyhow::Error>(false);
        }
        let picture = relay.ask("tools/call", json!({
            "name":"observe","arguments":{"window":"Subfloor desktop check passed"}
        })).await?;
        let picture = relay::result(&picture, |_| {});
        Ok(picture.ok && !picture.images.is_empty())
    };
    let ready = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(22), proof) => matches!(result, Ok(Ok(true))),
        () = withdrawn(granted.as_ref(), path) => false,
    };
    sqlx::query(
        "INSERT INTO box_desktop_proofs(machine_id,version,ready) VALUES($1,$2,$3)
         ON CONFLICT(machine_id) DO UPDATE SET version=$2,ready=$3,checked_at=clock_timestamp()",
    ).bind(box_id).bind(version).bind(ready).execute(&app.db).await?;
    Ok(())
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
    fn windows_desktop_line_fits_cmd() {
        crate::runner::remote::assert_windows_ssh_line("desktop attach and proof", ATTACH);
    }

    #[test]
    fn one_run_holds_a_desktop() {
        let machine = Uuid::new_v4();
        let hold = Hold::take(machine, Uuid::new_v4()).unwrap();
        assert!(Hold::take(machine, Uuid::new_v4()).is_none());
        drop(hold);
        assert!(Hold::take(machine, Uuid::new_v4()).is_some());
    }
}
