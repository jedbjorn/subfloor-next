//! An agent's way to other machines. A turn has no SSH of its own
//! (`runner::confine`): it names a machine and a command, and the host
//! checks both, connects and returns the output. `run_on_machine` runs a
//! command, `machine_output` follows, reads or stops one, and `test_box`
//! takes and gives back a test box.
//! `windows_desktop` sees and drives a Windows machine's desktop (`desktop`).
//!
//! Who: every project role in its chats, an Ask too, and DEV in a sprint,
//! also in its verification. A planning, review or conclusion step gets none. Where: machines attached to the
//! run's own project. A test box needs this run's lease. Of the others, a
//! member's work reaches the project's current one, as its checks do, and
//! an admin's every attached one. This server and production are never
//! reached (`dev::Machine::connect`). The rule is read again on every call
//! and while a command runs.
//!
//! A command belongs to its turn and ends with it. Each one is recorded in
//! `machine_commands`, without its output.
use super::boxes::{self, Caller, Request, rules};
use crate::{
    App,
    research::tool::{Pending, Reply},
    runner::{
        Job,
        client::Fault,
        dev::{Machine, withdrawn},
        remote::{self, End, Log},
    },
    vault::{detect, scrub},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::watch;
use uuid::Uuid;

mod desktop;
pub(crate) use desktop::DESKTOP;

pub(crate) const RUN: &str = "run_on_machine";
pub(crate) const OUTPUT: &str = "machine_output";
pub(crate) const BOX: &str = "test_box";
/// The longest one call waits, below every harness's own tool limit.
const MAX_WAIT: u64 = 240;
/// How long `run_on_machine` waits before it answers "still running".
const FIRST_WAIT: u64 = 120;
const DEFAULT_WAIT: u64 = 60;
/// The most output one answer carries.
const PAGE: u64 = 16 * 1024;
/// The longest command, as for `sc box run`.
const MAX_COMMAND: usize = 32 * 1024;
/// How often a running command's right to the machine is read again.
const WATCH: Duration = Duration::from_secs(2);
/// How often a held test box hears from its turn (`rules::HEARTBEAT_SECONDS`).
const BEAT: Duration = Duration::from_secs(15);

const RUN_FIELDS: &str = "Send machine and command, and optionally wait_seconds up to 240.";
const OUTPUT_FIELDS: &str = "Send id, and optionally from, wait_seconds up to 240 or stop.";
const BOX_FIELDS: &str = "Send action, and optionally machine, image, minutes, why or note.";
const LONG: &str = "Send a command of at most 32 KiB.";
const ENDED: &str = "This turn has ended, or access to the project was removed.";
const UNKNOWN: &str = "No command of this turn has that id.";
const DUPLICATE: &str = "Duplicate machine request refused.";
const UNAVAILABLE: &str = "Machines are unavailable now. Continue without them.";
/// What a releasing agent reads when the host finds changes on a box.
const CLEANUP: &str = "These changes appeared on the box during your run. Undo the ones you made, then release it again. For any that were there before you or come from the system, say why in note. DevOps cleans up what is left.";

/// Whose machines a turn may use. Set where a project assignment's job is
/// built; `offered` decides per turn.
#[derive(Clone)]
pub(crate) struct Grant {
    app: App,
    login: String,
    project: Uuid,
    conversation: Uuid,
    run: Uuid,
    role: String,
    /// Their names when the turn began, for the line in the chat.
    names: Vec<String>,
    /// A test box is among them.
    boxes: bool,
    /// A Windows machine is among them.
    windows: bool,
}

/// A machine this run may use, now.
#[derive(sqlx::FromRow)]
struct Usable {
    name: String,
    test_box: bool,
    /// This run holds it. Always true for a machine that is no test box.
    held: bool,
    paused: bool,
    setup: bool,
    #[sqlx(flatten)]
    machine: Machine,
}

impl Grant {
    /// None where the work gets no machine tools: another kind or role, or
    /// a project without another machine.
    pub(crate) async fn new(
        app: &App,
        login: &str,
        project: Uuid,
        conversation: Uuid,
        run: Uuid,
        role: &str,
        kind: &str,
    ) -> sqlx::Result<Option<Self>> {
        if !rules::may_take(role, kind) {
            return Ok(None);
        }
        let mut grant = Self {
            app: app.clone(),
            login: login.to_owned(),
            project,
            conversation,
            run,
            role: role.to_owned(),
            names: Vec::new(),
            boxes: false,
            windows: false,
        };
        let machines = grant.machines().await?;
        grant.boxes = machines.iter().any(|m| m.test_box);
        grant.windows = machines.iter().any(|m| m.machine.platform == "windows");
        grant.names = machines.into_iter().map(|m| m.name).collect();
        Ok((!grant.names.is_empty()).then_some(grant))
    }

    /// For the session fingerprint: a native session keeps the tools it
    /// started with, so one from before these tools hands off once.
    pub(crate) fn marker(&self) -> &'static str {
        match (self.boxes, self.windows) {
            (true, true) => "\nmachines, test box, desktop",
            (true, false) => "\nmachines, test box",
            (false, true) => "\nmachines, desktop",
            (false, false) => "\nmachines",
        }
    }

    fn scope(&self) -> detect::Scope {
        detect::Scope {
            project: Some(self.project),
            chat: Some(self.conversation),
            run: Some(self.run),
        }
    }

    fn caller(&self) -> Caller {
        Caller {
            app: self.app.clone(),
            run: self.run,
            conversation: self.conversation,
            project: self.project,
            login: self.login.clone(),
        }
    }

    /// The paired machine gets the project's test files before the command
    /// and reads them through `SF_TEST_FILES`. When it cannot, the command's
    /// output says so first.
    async fn test_files(&self, target: &Usable) -> String {
        let windows = target.machine.platform == "windows";
        let given = async {
            let repo: String = sqlx::query_scalar(
                "SELECT CASE WHEN r.worktree='' THEN p.path ELSE r.worktree END
                 FROM runs r JOIN conversations c ON c.id=r.conversation_id
                 JOIN projects p ON p.id=c.project_id WHERE r.id=$1",
            )
            .bind(self.run)
            .fetch_one(&self.app.db)
            .await?;
            crate::test_files::to_runner(
                &self.app.cfg.state,
                &target.machine,
                &target.name,
                &crate::test_files::Project::of(&self.app, self.project),
                std::path::Path::new(&repo),
                "HEAD",
                true,
                Some(self.run),
            )
            .await
        };
        let quoted = |text: &str| {
            if windows {
                format!("'{}'", text.replace('\'', "''"))
            } else {
                crate::runner::boxes::quote(text)
            }
        };
        match given.await {
            Ok(None) => String::new(),
            Ok(Some(path)) if windows => format!("$env:SF_TEST_FILES = {}\n", quoted(&path)),
            Ok(Some(path)) => format!("export SF_TEST_FILES={}\n", quoted(&path)),
            Err(e) => {
                let said = format!("SF_TEST_FILES is not set. {e}");
                format!("echo {}\n", quoted(&said))
            }
        }
    }

    /// Every machine this run may use now. Empty once the run ended or the
    /// person lost the project.
    async fn machines(&self) -> sqlx::Result<Vec<Usable>> {
        sqlx::query_as(
            "SELECT m.*,b.machine_id IS NOT NULL test_box,s.paused,
                s.setup_until>statement_timestamp() setup,
                b.machine_id IS NULL OR EXISTS(SELECT FROM box_leases l
                    WHERE l.machine_id=m.id AND l.run_id=r.id AND l.phase IN ('held','cleanup')) held
             FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN members a ON a.project_id=c.project_id AND a.login=c.owner_login
             JOIN projects p ON p.id=c.project_id
             JOIN project_environments e ON e.project_id=p.id
             JOIN dev_machines m ON m.id=e.machine_id AND m.kind<>'local'
             JOIN machine_maintenance s ON s.machine_id=m.id
             LEFT JOIN test_boxes b ON b.machine_id=m.id
             WHERE r.id=$1 AND c.id=$2 AND p.id=$3 AND c.owner_login=$4 AND c.role=$5
                AND r.status='running' AND NOT r.cancel_requested
                AND (b.machine_id IS NOT NULL OR p.machine_id=m.id OR a.role='admin')
             ORDER BY lower(m.name)",
        )
        .bind(self.run)
        .bind(self.conversation)
        .bind(self.project)
        .bind(&self.login)
        .bind(&self.role)
        .fetch_all(&self.app.db)
        .await
    }

    /// Whether a command may go on. An unreadable answer changes nothing.
    async fn still(&self, machine: Uuid) -> bool {
        self.machines().await.map_or(true, |all| {
            all.iter()
                .any(|m| m.machine.id == machine && m.held && !m.paused)
        })
    }

    async fn record(&self, name: &str, machine: Uuid, command: &str) -> sqlx::Result<i64> {
        record(&self.app, self.run, machine, name, &scrub::scrub(command)).await
    }
}

/// Record a command before the host connects.
pub(super) async fn record(
    app: &App,
    run: Uuid,
    machine: Uuid,
    name: &str,
    command: &str,
) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "INSERT INTO machine_commands(machine_id,machine,project_id,run_id,login,role,command)
         SELECT $2,$3,c.project_id,r.id,c.owner_login,c.role,$4
         FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$1 RETURNING id",
    )
    .bind(run)
    .bind(machine)
    .bind(name)
    .bind(command.replace('\0', ""))
    .fetch_one(&app.db)
    .await
}

pub(super) async fn finish(app: &App, id: i64, state: &str, code: Option<i32>) {
    let result = sqlx::query(
        "UPDATE machine_commands SET state=$2,exit_code=$3,finished_at=now()
         WHERE id=$1 AND state='running'",
    )
    .bind(id)
    .bind(state)
    .bind(code)
    .execute(&app.db)
    .await;
    if let Err(e) = result {
        eprintln!("Could not record how a machine command ended: {e}");
    }
}

/// Commands the last server process left open: nobody saw them end.
pub(crate) async fn recover(app: &App) -> sqlx::Result<()> {
    sqlx::query("UPDATE machine_commands SET state='lost',finished_at=now() WHERE state='running'")
        .execute(&app.db)
        .await?;
    Ok(())
}

/// The grant, where this turn has the tools.
pub(crate) fn offered(job: &Job) -> Option<&Grant> {
    job.machines.as_ref().filter(|_| {
        (matches!(job.kind.as_str(), "ask" | "build" | "sprint") || job.verifying) && !job.bot_pr
    })
}

pub(crate) struct Spec {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

fn specs(boxes: bool, windows: bool) -> Vec<Spec> {
    let mut specs = vec![
        Spec {
            name: RUN,
            description: "Run a command on another machine of this project. The host connects for you; SSH does not work from here. Leave machine out to see their names. It runs in the account's home folder, with sh or on Windows PowerShell, and gets no input. Returns the exit code and the end of the output; a longer command keeps running until this turn ends. What a command starts ends with it: to keep a server up, leave its command running.",
            schema: json!({"type":"object","properties":{
                "machine":{"type":"string","description":"The machine's name."},
                "command":{"type":"string","description":"A command line or a whole script."},
                "wait_seconds":{"type":"integer","description":"Seconds to wait before it answers with the command still running, 0 to 240. Default 120."}
            },"additionalProperties":false}),
        },
        Spec {
            name: OUTPUT,
            description: "Wait for a command started with run_on_machine, read more of its output, or stop it.",
            schema: json!({"type":"object","properties":{
                "id":{"type":"integer","description":"The command's id."},
                "from":{"type":"integer","description":"Read from this byte of the output. Default: its end."},
                "wait_seconds":{"type":"integer","description":"Seconds to wait for it to finish, 0 to 240. Default 60."},
                "stop":{"type":"boolean","description":"End the command."}
            },"required":["id"],"additionalProperties":false}),
        },
    ];
    if boxes {
        specs.push(Spec {
            name: BOX,
            description: "Use a test box: a disposable Linux machine for install and system tests. take waits in a fair queue; then run commands there with run_on_machine, where sudo works. send copies this checkout with its uncommitted changes to ~/work, extend adds minutes, release gives it back. A snapshot box is reset on release; save keeps it as an image for the next run, fresh for the updated system alone or ready for this project's dependencies too, and restarts it; on a rolling box, undo what you created first. Never store credentials there.",
            schema: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["list","take","send","save","extend","release"]},
                "machine":{"type":"string","description":"For take: the box's name. Default: the first one free."},
                "image":{"type":"string","enum":["fresh","ready"],"description":"For save, and for take on a snapshot box. Default for take: ready when there is one."},
                "minutes":{"type":"integer","description":"For take and extend, 5 to 1440. Default 45."},
                "why":{"type":"string","description":"For take: one line others in the queue see."},
                "note":{"type":"string","description":"For release: one line on changes you did not make."}
            },"required":["action"],"additionalProperties":false}),
        });
    }
    if windows {
        specs.push(Spec {
            name: DESKTOP,
            description: "See and use the desktop of this project's Windows machine: screenshots with numbered controls, clicks, typing, keys, waiting, and Python for the rest. Leave tool out once to read what each tool takes. observe first, then act on what it shows. One run holds a desktop at a time.",
            schema: json!({"type":"object","properties":{
                "machine":{"type":"string","description":"The machine's name. Not needed when there is one."},
                "tool":{"type":"string","description":"observe, act, wait or execute_script."},
                "args":{"type":"object","description":"That tool's own fields."}
            },"additionalProperties":false}),
        });
    }
    specs
}

/// A started command.
struct Started {
    id: i64,
    name: String,
    test_box: bool,
    log: Log,
    ended: watch::Receiver<Option<Ending>>,
    stop: watch::Sender<bool>,
}

#[derive(Clone)]
enum Ending {
    /// The host did not connect, and why.
    Refused(String),
    Ran {
        how: End,
        /// The turn lost the machine while it ran.
        revoked: bool,
    },
}

#[derive(Default)]
struct State {
    /// Each call's first answer, by call id.
    answers: HashMap<String, Reply>,
    started: Vec<Arc<Started>>,
    /// The request key of a take still in the queue.
    taking: Option<Uuid>,
    beating: bool,
    /// Open desktops by machine.
    desktops: HashMap<Uuid, desktop::Session>,
}

/// The machine tools of one lead turn. Its commands end when it is dropped.
pub(crate) struct Turn {
    grant: Grant,
    state: Arc<Mutex<State>>,
    /// Dropped with the turn: every task it started watches this.
    alive: watch::Sender<()>,
}

fn yes(text: impl Into<String>) -> Reply {
    Reply {
        ok: true,
        text: text.into(),
        images: Vec::new(),
    }
}
fn no(text: impl Into<String>) -> Reply {
    Reply {
        ok: false,
        text: text.into(),
        images: Vec::new(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunArgs {
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    wait_seconds: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputArgs {
    id: i64,
    #[serde(default)]
    from: Option<u64>,
    #[serde(default)]
    wait_seconds: Option<u64>,
    #[serde(default)]
    stop: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BoxArgs {
    action: String,
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    minutes: Option<i64>,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

/// Whether `tool` is one of these tools.
fn named(tool: &str) -> bool {
    matches!(tool, RUN | OUTPUT | BOX | DESKTOP)
}

impl Turn {
    pub(crate) fn new(grant: &Grant) -> Self {
        Self {
            grant: grant.clone(),
            state: Arc::default(),
            alive: watch::channel(()).0,
        }
    }

    pub(crate) fn specs(&self) -> Vec<Spec> {
        specs(self.grant.boxes, self.grant.windows)
    }

    pub(crate) fn handles(&self, tool: &str) -> bool {
        named(tool) && (self.grant.boxes || tool != BOX) && (self.grant.windows || tool != DESKTOP)
    }

    /// The line the chat shows for a call. Only a name the project has.
    pub(crate) fn line(&self, tool: &str, args: &Value) -> String {
        let name = args["machine"].as_str().unwrap_or_default().trim();
        let known = self
            .grant
            .names
            .iter()
            .find(|n| n.eq_ignore_ascii_case(name));
        match (tool, known) {
            (RUN, Some(name)) => format!("Running a command on {name}"),
            (RUN, None) => "Looking up this project's machines".into(),
            (DESKTOP, Some(name)) => format!("Using the desktop of {name}"),
            (DESKTOP, None) => "Using a Windows desktop".into(),
            (OUTPUT, _) => "Reading a machine's output".into(),
            _ => "Using a test box".into(),
        }
    }

    /// The answer to a repeated call id: its first answer, or a refusal
    /// while the first call is still open. A command never runs twice.
    pub(crate) fn replay(&self, call: &str) -> Reply {
        let state = self.state.lock().unwrap();
        state
            .answers
            .get(call)
            .cloned()
            .unwrap_or_else(|| no(DUPLICATE))
    }

    /// Answer a fresh call. The future owns what it needs, so a transport
    /// can poll it beside the harness's own events.
    pub(crate) fn call(&self, tool: &str, call: &str, args: Value) -> Pending {
        let grant = self.grant.clone();
        let state = self.state.clone();
        let alive = self.alive.subscribe();
        let (tool, call) = (tool.to_owned(), call.to_owned());
        Box::pin(async move {
            let reply = match tool.as_str() {
                RUN => run(&grant, &state, alive, args).await,
                OUTPUT => output(&grant, &state, args).await,
                DESKTOP => desktop::call(&grant, &state, args).await,
                _ => test_box(&grant, &state, alive, args).await,
            };
            state
                .lock()
                .unwrap()
                .answers
                .entry(call)
                .or_insert_with(|| reply.clone());
            reply
        })
    }
}

/// Resolves once the turn is gone.
async fn gone(mut alive: watch::Receiver<()>) {
    while alive.changed().await.is_ok() {}
}

fn listing(all: &[Usable]) -> String {
    let names: Vec<_> = all
        .iter()
        .map(|m| {
            let mut about = m.machine.platform.clone();
            if m.test_box {
                about += " test box";
            }
            if m.paused {
                about += ", paused";
            }
            format!("{} ({about})", m.name)
        })
        .collect();
    format!("This project's machines: {}.", names.join(", "))
}

async fn run(
    grant: &Grant,
    state: &Mutex<State>,
    alive: watch::Receiver<()>,
    args: Value,
) -> Reply {
    let Ok(args) = serde_json::from_value::<RunArgs>(args) else {
        return no(RUN_FIELDS);
    };
    let Ok(mut all) = grant.machines().await else {
        return no(UNAVAILABLE);
    };
    if all.is_empty() {
        return no(ENDED);
    }
    let name = args.machine.unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        return yes(listing(&all));
    }
    let Some(at) = all.iter().position(|m| m.name.eq_ignore_ascii_case(name)) else {
        return no(format!("No such machine here. {}", listing(&all)));
    };
    let command = args.command.unwrap_or_default();
    let wait = args.wait_seconds.unwrap_or(FIRST_WAIT);
    if command.trim().is_empty() || wait > MAX_WAIT {
        return no(RUN_FIELDS);
    }
    if command.len() > MAX_COMMAND || command.contains('\0') {
        return no(LONG);
    }
    let target = all.swap_remove(at);
    let (name, machine) = (target.name.clone(), target.machine.id);
    let Ok(id) = grant.record(&name, machine, &command).await else {
        return no(UNAVAILABLE);
    };
    let Ok(log) = Log::new() else {
        finish(&grant.app, id, "refused", None).await;
        return no(UNAVAILABLE);
    };
    let (stop, mut stopped) = watch::channel(false);
    let (end, ended) = watch::channel(None);
    let started = Arc::new(Started {
        id,
        name,
        test_box: target.test_box,
        log,
        ended,
        stop,
    });
    state.lock().unwrap().started.push(started.clone());
    let task = (grant.clone(), started.clone());
    // From here the command has a life of its own: a harness that gives up
    // on this call still finds it with `machine_output`.
    tokio::spawn(async move {
        let (grant, started) = task;
        let (cmd, script, _held) = match connect(&grant, &target, command).await {
            Ok(ready) => ready,
            Err(why) => {
                started.log.finish();
                finish(&grant.app, started.id, "refused", None).await;
                let _ = end.send(Some(Ending::Refused(why)));
                return;
            }
        };
        // A test box has its own connection: Tailscale SSH.
        let state = &grant.app.cfg.state;
        let granted = (!target.test_box)
            .then(|| target.machine.granted(state))
            .flatten();
        let revoked = AtomicBool::new(false);
        let stop = async {
            tokio::select! {
                _ = stopped.wait_for(|s| *s) => {}
                () = gone(alive) => {}
                () = async {
                    loop {
                        tokio::time::sleep(WATCH).await;
                        if !grant.still(machine).await {
                            break;
                        }
                    }
                } => revoked.store(true, Ordering::Relaxed),
                () = withdrawn(granted.as_ref(), state) => revoked.store(true, Ordering::Relaxed),
            }
        };
        let how = remote::run(cmd, &target.machine.platform, &script, &started.log, stop)
            .await
            .unwrap_or(End::NotStarted(Fault::NoAnswer));
        started.log.finish();
        let (kind, code) = match how {
            End::Exited(code) => ("exited", Some(code)),
            End::NotStarted(Fault::NoAnswer) => ("unanswered", None),
            End::NotStarted(_) => ("refused", None),
            End::Lost => ("lost", None),
            End::Stopped => ("stopped", None),
        };
        finish(&grant.app, started.id, kind, code).await;
        if started.test_box && matches!(how, End::Lost | End::Stopped) {
            grant.caller().unseen(machine).await;
        }
        let _ = end.send(Some(Ending::Ran {
            how,
            revoked: revoked.into_inner(),
        }));
    });
    answer(grant, &started, None, wait).await
}

/// The client for a machine this run may use, the script to send and what
/// keeps others off the machine meanwhile. Err is the agent's answer.
async fn connect(
    grant: &Grant,
    target: &Usable,
    command: String,
) -> Result<
    (
        tokio::process::Command,
        String,
        Option<boxes::exclusion::Check>,
    ),
    String,
> {
    let name = &target.name;
    if target.paused {
        return Err(format!("{name} is paused."));
    }
    if target.test_box {
        if !target.held {
            return Err(format!("Take {name} first. This run does not hold it."));
        }
        let (box_target, layer) = grant
            .caller()
            .connection(target.machine.id)
            .await
            .map_err(|e| e.1)?;
        let cmd = crate::runner::boxes::connect(&box_target).map_err(|_| UNAVAILABLE)?;
        return Ok((cmd, layer + &command, None));
    }
    if target.setup {
        return Err(format!("{name} is being set up. Try again later."));
    }
    let held = boxes::exclusion::begin(&grant.app.db, target.machine.id)
        .await
        .map_err(str::to_owned)?;
    let cmd = target
        .machine
        .connect(&grant.app.cfg.state)
        .await
        .map_err(|e| format!("The host cannot use {name} now. {e}"))?;
    let prefix = grant.test_files(target).await;
    Ok((cmd, prefix + &command, Some(held)))
}

async fn output(grant: &Grant, state: &Mutex<State>, args: Value) -> Reply {
    let Ok(args) = serde_json::from_value::<OutputArgs>(args) else {
        return no(OUTPUT_FIELDS);
    };
    let started = {
        let state = state.lock().unwrap();
        state.started.iter().find(|s| s.id == args.id).cloned()
    };
    let Some(started) = started else {
        return no(UNKNOWN);
    };
    let mut wait = args
        .wait_seconds
        .unwrap_or(if args.from.is_some() { 0 } else { DEFAULT_WAIT });
    if wait > MAX_WAIT {
        return no(OUTPUT_FIELDS);
    }
    if args.stop == Some(true) {
        let _ = started.stop.send(true);
        wait = wait.max(5);
    }
    answer(grant, &started, args.from, wait).await
}

/// Wait for the command, then say how it stands with a piece of its output.
async fn answer(grant: &Grant, started: &Started, from: Option<u64>, wait: u64) -> Reply {
    let mut ended = started.ended.clone();
    let _ = tokio::time::timeout(Duration::from_secs(wait), ended.wait_for(Option::is_some)).await;
    let ending = ended.borrow().clone();
    let (id, name) = (started.id, &started.name);
    let mut ok = true;
    let answered =
        matches!(ending, Some(Ending::Ran { how, .. }) if !matches!(how, End::NotStarted(_)));
    let mut text = match ending {
        None => format!(
            "Command {id} is still running on {name}. {OUTPUT} waits for it, reads more or stops it."
        ),
        Some(Ending::Refused(why)) => return no(why),
        Some(Ending::Ran { how, revoked }) => match how {
            End::Exited(code) => format!("Command {id} on {name} ended with exit code {code}."),
            End::Stopped if revoked => {
                ok = false;
                format!("Command {id} was stopped: this run may no longer use {name}.")
            }
            End::Stopped => format!("Command {id} on {name} was stopped."),
            End::NotStarted(fault) => {
                ok = false;
                match fault {
                    Fault::Client => format!(
                        "The server could not start its connection to {name}. The command did not run."
                    ),
                    Fault::Refused => {
                        format!("{name} refused the connection. The command did not run.")
                    }
                    Fault::NoAnswer => {
                        format!("{name} did not answer. The command did not run.")
                    }
                }
            }
            End::Lost => {
                ok = false;
                format!(
                    "The connection to {name} ended before command {id} did. Its effect is unknown: check there before you run it again."
                )
            }
        },
    };
    let Ok(window) = started.log.window(from, PAGE) else {
        return no(format!("{text}\nIts output could not be read."));
    };
    detect::seen(
        detect::At::new("machine output", detect::Direction::Command)
            .scope(grant.scope())
            .detail(name.clone()),
        &window.raw,
    );
    if window.from > 0 || window.to < window.total {
        text += &format!(
            "\nOutput bytes {} to {} of {}; {OUTPUT} with id {id} and from reads the rest:",
            window.from, window.to, window.total
        );
    } else if window.total > 0 {
        text += "\nOutput:";
    } else if answered {
        text += "\nNo output.";
    }
    if !window.text.is_empty() {
        text.push('\n');
        text += &window.text;
    }
    if window.dropped > 0 {
        text += &format!("\n[{} more bytes were not kept.]", window.dropped);
    }
    Reply {
        ok,
        text,
        images: Vec::new(),
    }
}

async fn test_box(
    grant: &Grant,
    state: &Mutex<State>,
    alive: watch::Receiver<()>,
    args: Value,
) -> Reply {
    let Ok(args) = serde_json::from_value::<BoxArgs>(args) else {
        return no(BOX_FIELDS);
    };
    // The host keeps a box for a run it hears from, as `sc` does for Codex.
    if !std::mem::replace(&mut state.lock().unwrap().beating, true) {
        let (app, run) = (grant.app.clone(), grant.run);
        tokio::spawn(async move {
            let beat = async {
                loop {
                    boxes::heartbeat(&app, run).await;
                    tokio::time::sleep(BEAT).await;
                }
            };
            tokio::select! {
                () = gone(alive) => {}
                () = beat => {}
            }
        });
    }
    let caller = grant.caller();
    let result = match args.action.as_str() {
        "list" => caller.handle(Request::List).await,
        "take" => take(&caller, state, args).await,
        "send" => caller.handle(Request::Put).await,
        "extend" => {
            let minutes = args.minutes.unwrap_or(45);
            caller.handle(Request::Extend { minutes }).await
        }
        "release" => {
            // Nothing of this run goes on there once the box is given back.
            quiet(state).await;
            caller.handle(Request::Release { note: args.note }).await
        }
        "save" => match args.image {
            Some(image) => {
                quiet(state).await;
                save(&caller, image).await
            }
            None => return no(BOX_FIELDS),
        },
        _ => return no(BOX_FIELDS),
    };
    match result {
        Ok(mut value) => {
            if !value["guidance"].is_null() {
                value["guidance"] = json!(CLEANUP);
            }
            yes(scrub::scrub_owned(value.to_string()))
        }
        Err(e) if e.0.is_client_error() => no(e.1),
        Err(_) => no(UNAVAILABLE),
    }
}

/// End this turn's commands on its test box.
async fn quiet(state: &Mutex<State>) {
    let running: Vec<_> = state.lock().unwrap().started.clone();
    for started in running.iter().filter(|s| s.test_box) {
        let _ = started.stop.send(true);
        let mut ended = started.ended.clone();
        let _ = ended.wait_for(Option::is_some).await;
    }
}

/// Save the box as an image and wait until it runs again.
async fn save(caller: &Caller, image: String) -> crate::Api<Value> {
    let until = tokio::time::Instant::now() + Duration::from_secs(MAX_WAIT);
    let mut result = caller.handle(Request::Save { image }).await;
    while result.as_ref().is_ok_and(|v| v["state"] == "saving") {
        if tokio::time::Instant::now() >= until {
            return result.map(|mut v| {
                v["message"] = json!("Still saving. Take the box again to see when it is ready.");
                v
            });
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        result = caller.handle(Request::Saved).await;
    }
    result
}

/// Take a box, waiting in its queue as long as one call may.
async fn take(caller: &Caller, state: &Mutex<State>, args: BoxArgs) -> crate::Api<Value> {
    let until = tokio::time::Instant::now() + Duration::from_secs(MAX_WAIT);
    let key = *state
        .lock()
        .unwrap()
        .taking
        .get_or_insert_with(Uuid::new_v4);
    loop {
        let result = caller
            .handle(Request::Take {
                name: args.machine.clone(),
                image: args.image.clone(),
                minutes: args.minutes.unwrap_or(45),
                why: args.why.clone().unwrap_or_else(|| "Testing".into()),
                request_key: key,
            })
            .await;
        let waiting = result
            .as_ref()
            .is_ok_and(|v| v["state"] == "waiting" || v["state"] == "preparing");
        if !waiting {
            state.lock().unwrap().taking = None;
            return result;
        }
        if tokio::time::Instant::now() >= until {
            return result.map(|mut v| {
                v["message"] = json!("Still waiting. Take it again to keep your place.");
                v
            });
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests;
