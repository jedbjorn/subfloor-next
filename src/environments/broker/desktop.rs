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
    research::tool::Reply,
    runner::process::ProcessGroup,
    vault::{detect, scrub},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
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
/// One message: a few full screenshots.
const LINE: u64 = 32 * 1024 * 1024;
/// The most text one answer carries.
const TEXT: usize = 64 * 1024;

/// Which run holds each machine's desktop.
static HELD: LazyLock<Mutex<HashMap<Uuid, Uuid>>> = LazyLock::new(Mutex::default);

struct Hold(Uuid);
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
    child: Child,
    _group: ProcessGroup,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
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

/// One JSON message, or None at the end. A login script's text is skipped.
async fn message(input: &mut (impl AsyncRead + Unpin + AsyncBufReadExt)) -> Result<Option<Value>> {
    let mut line = Vec::new();
    loop {
        line.clear();
        if (&mut *input)
            .take(LINE)
            .read_until(b'\n', &mut line)
            .await?
            == 0
        {
            return Ok(None);
        }
        ensure!(line.ends_with(b"\n"), "The answer was cut off or too large");
        if let Ok(value @ Value::Object(_)) = serde_json::from_slice(&line) {
            return Ok(Some(value));
        }
    }
}

impl Session {
    async fn open(mut cmd: Command, hold: Hold) -> Result<Self> {
        let mut child = cmd
            .arg(ATTACH)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let group = ProcessGroup(child.id().context("missing child PID")? as i32);
        let mut session = Self {
            input: child.stdin.take().context("no stdin")?,
            output: BufReader::new(child.stdout.take().context("no stdout")?),
            child,
            _group: group,
            next: 0,
            used: Instant::now(),
            _hold: hold,
        };
        let hello = json!({"protocolVersion":"2025-06-18","capabilities":{},
            "clientInfo":{"name":"subfloor","version":env!("CARGO_PKG_VERSION")}});
        match session.ask("initialize", hello).await {
            Ok(_) => {}
            Err(e) => return Err(session.why().await.unwrap_or(e)),
        }
        session
            .send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await?;
        Ok(session)
    }

    /// What dos-win-mcp said when it could not start. The SSH client's own
    /// messages (it exits with 255) name the address and are left out.
    async fn why(&mut self) -> Option<anyhow::Error> {
        let mut err = self.child.stderr.take()?;
        let mut said = Vec::new();
        let read = async {
            let _ = (&mut err).take(8192).read_to_end(&mut said).await;
            self.child.wait().await
        };
        let status = tokio::time::timeout(Duration::from_secs(5), read)
            .await
            .ok()?
            .ok()?;
        let said = String::from_utf8_lossy(&said);
        let last = said.lines().rev().find(|l| !l.trim().is_empty())?.trim();
        (status.code() != Some(255)).then(|| anyhow::anyhow!("It said: {}", scrub::scrub(last)))
    }

    async fn send(&mut self, value: Value) -> Result<()> {
        let mut line = serde_json::to_vec(&value)?;
        line.push(b'\n');
        self.input.write_all(&line).await?;
        Ok(self.input.flush().await?)
    }

    async fn ask(&mut self, method: &str, params: Value) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        while let Some(mut value) = message(&mut self.output).await? {
            // Its notifications and log lines carry no answer.
            if value["id"] != id || !value["method"].is_null() {
                continue;
            }
            if let Some(why) = value["error"]["message"].as_str() {
                bail!("{}", scrub::scrub(why));
            }
            return Ok(value["result"].take());
        }
        bail!("The connection closed")
    }
}

/// The installed tools as the agent reads them.
fn manual(tools: &Value) -> String {
    let mut text = String::from("Pass one of these as tool, with its fields in args.");
    for tool in tools["tools"].as_array().into_iter().flatten() {
        text += &format!(
            "\n\n{}: {}\nargs: {}",
            tool["name"].as_str().unwrap_or_default(),
            tool["description"].as_str().unwrap_or_default(),
            json!({"properties":tool["inputSchema"]["properties"],"required":tool["inputSchema"]["required"],
                "$defs":tool["inputSchema"]["$defs"]}),
        );
    }
    text
}

/// A tool's result as an answer: its text, then its pictures.
fn result(value: &Value, seen: impl FnOnce(&str)) -> Reply {
    let parts = || value["content"].as_array().into_iter().flatten();
    let text: Vec<_> = parts().filter_map(|p| p["text"].as_str()).collect();
    let text = text.join("\n");
    seen(&text);
    let mut text = scrub::scrub(&text).into_owned();
    if text.len() > TEXT {
        text.truncate(text.floor_char_boundary(TEXT));
        text += "\n[cut here; ask for less, such as fewer controls]";
    }
    Reply {
        ok: value["isError"] != true,
        text,
        images: parts()
            .filter(|p| p["type"] == "image" && p["mimeType"] == "image/png")
            .filter_map(|p| p["data"].as_str().map(str::to_owned))
            .collect(),
    }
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
    // Out of the turn's state while in use: a dropped call closes it.
    let open = state.lock().unwrap().desktops.remove(&machine);
    let mut session = match open {
        Some(session) if !target.paused && !target.setup => session,
        _ => match start(grant, &target).await {
            Ok(session) => session,
            Err(why) => {
                close("refused").await;
                return no(why);
            }
        },
    };
    let work = async {
        if tool.is_empty() {
            return session.ask("tools/list", json!({})).await;
        }
        let params = json!({"name":tool,"arguments":fields});
        session.ask("tools/call", params).await
    };
    let revoked = async {
        loop {
            tokio::time::sleep(WATCH).await;
            if !grant.still(machine).await {
                break;
            }
        }
    };
    let answer = tokio::select! {
        answer = tokio::time::timeout(CALL, work) => answer,
        () = revoked => {
            close("stopped").await;
            return no(format!("Stopped: this run may no longer use {name}."));
        }
    };
    let value = match answer {
        Ok(Ok(value)) => value,
        failed => {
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
    keep(state, machine, session);
    if tool.is_empty() {
        return yes(manual(&value));
    }
    result(&value, |text| {
        detect::seen(
            detect::At::new("machine output", detect::Direction::Command)
                .scope(grant.scope())
                .detail(name.clone()),
            text,
        );
    })
}

/// Hold the desktop and connect. Err is the agent's answer.
async fn start(grant: &Grant, target: &Usable) -> Result<Session, String> {
    let name = &target.name;
    let Some(hold) = Hold::take(target.machine.id, grant.run) else {
        return Err(format!(
            "Another run is using the desktop of {name}. Do something else first, then try again."
        ));
    };
    let (cmd, _, _check) = connect(grant, target, String::new()).await?;
    match tokio::time::timeout(START, Session::open(cmd, hold)).await {
        Ok(Ok(session)) => Ok(session),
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
    fn an_answer_keeps_its_text_and_its_pictures() {
        let value = json!({"content":[{"type":"text","text":"1 button OK"},
            {"type":"image","mimeType":"image/png","data":"iVBORw0="},
            {"type":"image","mimeType":"image/svg+xml","data":"PHN2Zz4="}],"isError":false});
        let mut scanned = String::new();
        let reply = result(&value, |t| scanned = t.to_owned());
        assert_eq!((reply.ok, reply.text.as_str()), (true, "1 button OK"));
        assert_eq!(
            (reply.images, scanned.as_str()),
            (vec!["iVBORw0=".to_owned()], "1 button OK")
        );
        let long = json!({"content":[{"type":"text","text":"é".repeat(TEXT)}],"isError":true});
        let reply = result(&long, |_| ());
        assert!(!reply.ok && reply.text.len() < TEXT + 100 && reply.text.contains("[cut here"));
    }

    #[test]
    fn one_run_holds_a_desktop() {
        let machine = Uuid::new_v4();
        let hold = Hold::take(machine, Uuid::new_v4()).unwrap();
        assert!(Hold::take(machine, Uuid::new_v4()).is_none());
        drop(hold);
        assert!(Hold::take(machine, Uuid::new_v4()).is_some());
    }

    #[tokio::test]
    async fn a_greeting_before_the_first_message_is_skipped() {
        let mut input = BufReader::new(&b"Welcome\r\n{\"id\":1}\n{\"id\""[..]);
        assert_eq!(message(&mut input).await.unwrap(), Some(json!({"id":1})));
        assert!(message(&mut input).await.is_err(), "half a message");
    }
}
