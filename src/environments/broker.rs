//! An agent's way to other machines. A turn has no SSH of its own
//! (`runner::confine`): it names a machine and a command, and the host
//! checks both, connects and returns the output. `run_on_machine` runs a
//! command, `machine_output` follows, reads or stops one, and `test_box`
//! takes and gives back a test box.
//! `windows_desktop` sees and drives a Windows machine's desktop (`desktop`).
//!
//! Who: every project role in its chats, an Ask too, and DEV in a sprint,
//! also in its verification. A planning, review or conclusion step gets none.
//! Where: the shared pool and machines attached to the run's own project.
//! A Windows pool machine uses its dev connection during each call.
//! Other test boxes need this run's lease. Of the attached machines, a
//! member's work reaches the project's current one, as its checks do, and
//! an admin's every attached one. This server and production are never
//! reached (`dev::Machine::connect`). The rule is read again on every call
//! and while a command runs.
//!
//! A command belongs to its turn and ends with it. Each one is recorded in
//! `machine_commands`, without its output.
use super::boxes::{self, Caller, Request, exclusion, manage::WINDOWS_TOOLS, rules};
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
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{OnceCell, watch};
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
const BOX_FIELDS: &str = "Supply a test box action and the fields for that action.";
const LONG: &str = "Send a command of at most 32 KiB.";
const ENDED: &str = "This turn has ended, or access to the project was removed.";
const UNKNOWN: &str = "No command of this turn has that id.";
const DUPLICATE: &str = "Duplicate machine request refused.";
const UNAVAILABLE: &str = "Machines are unavailable now. Continue without them.";
const WINDOWS_WAIT: Duration = Duration::from_secs(30);
const WINDOWS_CLEANUP: Duration = Duration::from_secs(60);
/// What a releasing agent reads when the host finds changes on a box.
const CLEANUP: &str = "These changes appeared on the box during your run. Undo the ones you made, then release it again. For any that were there before you or come from the system, say why in note. The host checks again and flags unresolved changes for the owner.";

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
    /// A Windows machine is among them.
    windows: bool,
}

/// A machine this run may use, now.
#[derive(sqlx::FromRow)]
struct Usable {
    name: String,
    test_box: bool,
    /// Only this run's current batch, never another borrower's lease.
    lease: Option<Uuid>,
    paused: bool,
    setup: bool,
    #[sqlx(flatten)]
    machine: Machine,
}

impl Usable {
    fn pool_windows(&self) -> bool {
        self.test_box && self.machine.platform == "windows"
    }

    fn approved_windows(&self, state: &std::path::Path) -> Option<Machine> {
        let mut machine = self.machine.clone();
        machine.granted(state)?.bind(&mut machine).ok()?;
        Some(machine)
    }

    fn uses_loan(&self) -> bool {
        self.test_box && self.machine.platform != "windows"
    }
}

impl Grant {
    /// An authorized turn may ask for a box before the first one appears.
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
            windows: false,
        };
        let machines = grant.machines().await?;
        if machines.is_empty() && !grant.active().await? {
            return Ok(None);
        }
        grant.windows = machines.iter().any(|m| m.machine.platform == "windows");
        grant.names = machines.into_iter().map(|m| m.name).collect();
        Ok(Some(grant))
    }

    /// An empty inventory does not tell us whether the caller lost access.
    async fn active(&self) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM runs r WHERE r.id=$4 AND r.conversation_id=$5
                AND box_authorized($1,$2,$3,r.id,NULL,NULL,NULL,false))",
        )
        .bind(self.project)
        .bind(&self.login)
        .bind(&self.role)
        .bind(self.run)
        .bind(self.conversation)
        .fetch_one(&self.app.db)
        .await
    }

    /// For the session fingerprint: a native session keeps the tools it
    /// started with, so one from before these tools hands off once.
    pub(crate) fn marker(&self) -> &'static str {
        if self.windows {
            "\nmachines, shared test box, desktop"
        } else {
            "\nmachines, shared test box"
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
    async fn test_files(&self, target: &Usable, machine: &Machine) -> String {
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
                machine,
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
            "SELECT m.id,m.name,m.kind,m.revision,m.runner,m.address,
                coalesce(b.platform,m.platform) platform,b.machine_id IS NOT NULL test_box,
                coalesce(b.paused,s.paused) paused,
                s.setup_until>statement_timestamp() setup,l.id AS lease
             FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN members a ON a.project_id=c.project_id AND a.login=c.owner_login
             JOIN projects p ON p.id=c.project_id
             JOIN dev_machines m ON m.kind<>'local'
             JOIN machine_maintenance s ON s.machine_id=m.id
             LEFT JOIN box_pool b ON b.machine_id=m.id
             LEFT JOIN box_leases l ON l.machine_id=b.machine_id AND l.run_id=r.id
                 AND l.phase IN ('held','cleanup') AND l.until>statement_timestamp()
                 AND l.heartbeat_until>statement_timestamp()
             LEFT JOIN dev_environments e ON e.project_id=p.id AND e.machine_id=m.id
             WHERE r.id=$1 AND c.id=$2 AND p.id=$3 AND c.owner_login=$4 AND c.role=$5
                AND r.status='running' AND NOT r.cancel_requested
                AND (b.live OR (b.machine_id IS NULL AND e.machine_id IS NOT NULL
                    AND NOT EXISTS(SELECT FROM box_aliases x WHERE x.machine_id=m.id)
                    AND (p.machine_id=m.id OR a.role='admin')))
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

    /// Whether a command may go on.
    async fn still(&self, target: &Usable) -> bool {
        self.machines().await.is_ok_and(|all| {
            all.iter().any(|m| {
                m.machine.id == target.machine.id
                    && m.machine.revision == target.machine.revision
                    && m.test_box == target.test_box
                    && m.lease == target.lease
                    && !m.paused
                    && !m.setup
            })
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

fn specs(windows: bool) -> Vec<Spec> {
    let mut specs = vec![
        Spec {
            name: RUN,
            description: "Run a command on another machine. The host connects for you; SSH does not work from here. Leave machine out to see their names. Use Windows pool machines directly. The command runs in the account's home folder, with sh or on Windows PowerShell, and gets no input. Returns the exit code and the end of the output; a longer command keeps running until this turn ends. What a command starts ends with it: to keep a server up, leave its command running.",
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
        Spec {
            name: BOX,
            description: "Borrow a shared test box, also when this project uses Local. It needs no assignment, approval or message to another role and changes no dev setting. take waits for the first compatible free box. Use run_on_machine there. send copies this checkout with uncommitted changes to ~/work. Finish the current batch and release before another when someone waits. On rolling boxes use scratch or $TMPDIR, preserve working shared dependencies and updates, and clean up only your run. Managed boxes reset automatically. Only use save for an intentional managed image change. Never request backup confirmation. Never store credentials there.",
            schema: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["list","take","send","save","extend","release"]},
                "machine":{"type":"string","description":"For take: the box's name. Default: the first one free."},
                "platform":{"type":"string","enum":["linux","macos","windows"]},
                "capabilities":{"type":"array","items":{"type":"string"},"description":"Required tools for take."},
                "image":{"type":"string","enum":["fresh","ready"],"description":"For save, and for take on a snapshot box. Default for take: ready when there is one."},
                "minutes":{"type":"integer","description":"For take and extend, 5 to 1440. Default 45."},
                "why":{"type":"string","description":"For take: describe this batch in one line."},
                "note":{"type":"string","description":"For release: one line on changes you did not make."}
            },"required":["action"],"additionalProperties":false}),
        },
    ];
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
    beating: bool,
    /// Open desktops by machine.
    desktops: HashMap<Uuid, desktop::Session>,
    /// Calls own the strong references, including while they wait for the guest.
    windows: HashMap<Uuid, Weak<OnceCell<WindowsReservation>>>,
}

struct WindowsReservation {
    _check: exclusion::Check,
    cleanup_done: OnceCell<()>,
    cleanup_deadline: tokio::time::Instant,
    desktop: tokio::sync::Mutex<()>,
}

async fn windows_reservation(
    grant: &Grant,
    state: &Mutex<State>,
    target: &Usable,
) -> Result<Option<Arc<OnceCell<WindowsReservation>>>, String> {
    if !target.pool_windows() || target.paused || target.setup {
        return Ok(None);
    }
    let reservation = {
        let mut state = state.lock().unwrap();
        let slot = state.windows.entry(target.machine.id).or_default();
        slot.upgrade().unwrap_or_else(|| {
            let cell = Arc::new(OnceCell::new());
            *slot = Arc::downgrade(&cell);
            cell
        })
    };
    let held = tokio::time::timeout(
        WINDOWS_WAIT,
        reservation.get_or_try_init(|| async {
            loop {
                if !grant.still(target).await {
                    return Err(ENDED.to_owned());
                }
                if let Ok(check) = exclusion::begin(&grant.app.db, target.machine.id).await {
                    if !check.shared() {
                        return Err(ENDED.to_owned());
                    }
                    return Ok(WindowsReservation {
                        _check: check,
                        cleanup_done: OnceCell::new(),
                        cleanup_deadline: tokio::time::Instant::now() + WINDOWS_CLEANUP,
                        desktop: Default::default(),
                    });
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }),
    )
    .await
    .map_err(|_| {
        format!(
            "Another run or check is using {} right now. Try again in a moment, or use another machine.",
            target.name
        )
    })??;
    held.cleanup_done
        .get_or_init(|| async {
            if let Some(machine) = target.approved_windows(&grant.app.cfg.state) {
                let cleanup =
                    crate::test_files::clear_windows(&grant.app, &machine, Some(grant.project));
                match tokio::time::timeout_at(held.cleanup_deadline, cleanup).await {
                    Ok(Ok(())) => {}
                    Ok(Err(_)) => eprintln!("Windows Test files cleanup failed."),
                    Err(_) => eprintln!("Windows Test files cleanup timed out."),
                }
            }
        })
        .await;
    Ok(Some(reservation))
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
    platform: Option<String>,
    #[serde(default)]
    capabilities: Vec<String>,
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
        specs(self.grant.windows)
    }

    pub(crate) fn handles(&self, tool: &str) -> bool {
        named(tool) && (self.grant.windows || tool != DESKTOP)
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
    state: &Arc<Mutex<State>>,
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
        let empty = "No machines are available yet. Use test_box to wait for one.";
        return match grant.active().await {
            Ok(true) if args.machine.is_none() && args.command.is_none() => yes(empty),
            Ok(true) => no(empty),
            Ok(false) => no(ENDED),
            Err(_) => no(UNAVAILABLE),
        };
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
        test_box: target.uses_loan(),
        log,
        ended,
        stop,
    });
    state.lock().unwrap().started.push(started.clone());
    let task = (grant.clone(), started.clone());
    let turn = state.clone();
    // From here the command has a life of its own: a harness that gives up
    // on this call still finds it with `machine_output`.
    tokio::spawn(async move {
        let (grant, started) = task;
        let _using = if target.uses_loan() {
            Some(boxes::lease::using(machine).await)
        } else {
            None
        };
        let ready = async {
            let pool = windows_reservation(&grant, &turn, &target).await?;
            let connection = connect(&grant, &target, command, pool.as_deref()).await?;
            Ok::<_, String>((connection, pool))
        };
        let ready = if target.pool_windows() {
            tokio::select! {
                done = ready => done,
                _ = stopped.wait_for(|s| *s) => Err("The command was stopped.".into()),
                () = gone(alive.clone()) => Err(ENDED.into()),
            }
        } else {
            ready.await
        };
        drop(turn);
        let ((cmd, script, _held), pool) = match ready {
            Ok(ready) => ready,
            Err(why) => {
                started.log.finish();
                finish(&grant.app, started.id, "refused", None).await;
                let _ = end.send(Some(Ending::Refused(why)));
                return;
            }
        };
        let state = &grant.app.cfg.state;
        let granted = (!target.uses_loan())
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
                        if !grant.still(&target).await {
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
        drop(pool);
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
    pool: Option<&OnceCell<WindowsReservation>>,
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
    if target.setup {
        return Err(format!("{name} is being set up. Try again later."));
    }
    if target.uses_loan() {
        if target.lease.is_none() || !grant.still(target).await {
            return Err(format!("Take {name} first. This run does not hold it."));
        }
        let (box_target, layer) = grant
            .caller()
            .connection(target.machine.id)
            .await
            .map_err(|e| e.1)?;
        let cmd = crate::runner::boxes::connect(&box_target)
            .await
            .map_err(|_| UNAVAILABLE)?;
        if !grant.still(target).await {
            return Err(ENDED.into());
        }
        return Ok((cmd, layer + &command, None));
    }
    let held = if target.pool_windows() {
        if pool.and_then(OnceCell::get).is_none() {
            return Err(ENDED.into());
        }
        None
    } else {
        let held = exclusion::begin(&grant.app.db, target.machine.id)
            .await
            .map_err(str::to_owned)?;
        // A private target may have joined the pool since lookup.
        if held.shared() {
            return Err(ENDED.into());
        }
        Some(held)
    };
    if !grant.still(target).await {
        return Err(ENDED.into());
    }
    let state = &grant.app.cfg.state;
    let approved;
    let machine = if target.pool_windows() {
        approved = target.approved_windows(state).ok_or_else(|| {
            format!("{name} needs a connection the owner approves; DevOps proposes it.")
        })?;
        &approved
    } else {
        &target.machine
    };
    let cmd = machine
        .connect(state)
        .await
        .map_err(|e| format!("The host cannot use {name} now. {e}"))?;
    let prefix = grant.test_files(target, machine).await;
    if !grant.still(target).await
        || (!prefix.is_empty()
            && machine.preflight(state).await.is_err())
    {
        return Err(ENDED.into());
    }
    Ok((cmd, prefix + &command, held))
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
    if args.action == "take" {
        let windows = match (args.platform.as_deref(), args.machine.as_deref()) {
            (Some("windows"), _) => true,
            (None, Some(name)) => match sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM dev_machines d JOIN box_aliases a ON a.machine_id=d.id
                 JOIN test_boxes b ON b.machine_id=a.box_id
                 WHERE lower(d.name)=lower($1) AND b.live AND b.platform='windows')",
            )
            .bind(name.trim())
            .fetch_one(&grant.app.db)
            .await
            {
                Ok(windows) => windows,
                Err(_) => return no(UNAVAILABLE),
            },
            _ => false,
        };
        if windows {
            return match grant.active().await {
                Ok(true) => no(WINDOWS_TOOLS),
                Ok(false) => no(ENDED),
                Err(_) => no(UNAVAILABLE),
            };
        }
    }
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
        "take" => take(&caller, args).await,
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

/// Stay with the same request until the host grants it or reports a
/// blocker. Subscribe before looking so a fast grant cannot be missed.
async fn take(caller: &Caller, args: BoxArgs) -> crate::Api<Value> {
    let mut key = Uuid::new_v4();
    let mut changes = caller.app.events.subscribe();
    loop {
        let result = caller
            .handle(Request::Take {
                name: args.machine.clone(),
                image: args.image.clone(),
                platform: args.platform.clone(),
                capabilities: args.capabilities.clone(),
                minutes: args.minutes.unwrap_or(45),
                why: args.why.clone().unwrap_or_else(|| "Testing".into()),
                request_key: key,
            })
            .await?;
        if result["state"] != "waiting" && result["state"] != "preparing" {
            return Ok(result);
        }
        if let Some(batch) = result["request_key"].as_str() {
            key = Uuid::parse_str(batch).expect("host batch ID");
        }
        let _ = tokio::time::timeout(BEAT, changes.recv()).await;
    }
}

#[cfg(test)]
mod tests;
