//! An agent's way to other machines. A turn has no SSH of its own
//! (`runner::confine`): it names a machine and a command, and the host
//! checks both, connects and returns the output. `run_on_machine` runs a
//! command, `machine_output` follows, reads or stops one, and `test_box`
//! takes and gives back a test box.
//! `windows_desktop` sees and drives a Windows machine's desktop (`desktop`).
//!
//! Project roles and DevOps reach the shared pool. The first call checks out
//! a box on every platform for the turn. Private dev targets follow project
//! access and the approved connection. This server and production are refused.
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
        dev::{Machine, TAILNET_OFFLINE, withdrawn},
        remote::{self, End, Log, WindowsCommand},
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
mod files;
pub(crate) use desktop::{DESKTOP, prove_pool_desktop};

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
/// The longest command.
const MAX_COMMAND: usize = 32 * 1024;
/// How often a running command's right to the machine is read again.
const WATCH: Duration = Duration::from_secs(2);
/// How often a held test box hears from its turn (`rules::HEARTBEAT_SECONDS`).
const BEAT: Duration = Duration::from_secs(15);

const RUN_FIELDS: &str = "Send machine and command. You can also send keys by vault name, wait_seconds up to 240, or admin on Windows.";
const OUTPUT_FIELDS: &str = "Send id, and optionally from, wait_seconds up to 240 or stop.";
const BOX_FIELDS: &str = "Supply a test box action and the fields for that action.";
const LONG: &str = "Send a command of at most 32 KiB.";
const ENDED: &str = "This turn has ended, or access to the project was removed.";
const UNKNOWN: &str = "No command of this turn has that id.";
const DUPLICATE: &str = "Duplicate machine request refused.";
const UNAVAILABLE: &str = "Machines are unavailable now. Continue without them.";

/// OPS keeps its grant in the run and its scope in the conversation.
/// Ordinary runs use the same membership and liveness as box loans.
const AUTHORITY: &str = "WITH authority AS (
    SELECT c.project_id,c.role,r.id,p.machine_id,m.role='admin' AS admin
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    LEFT JOIN projects p ON p.id=c.project_id
    LEFT JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE r.id=$1 AND c.id=$2 AND c.project_id IS NOT DISTINCT FROM $3
      AND c.owner_login=$4 AND c.role=$5 AND r.status='running' AND NOT r.cancel_requested
      AND CASE WHEN c.role='OPS' THEN
          r.kind='ask' AND EXISTS(SELECT FROM ops_requests q WHERE q.run_id=r.id)
          AND ((c.project_id IS NULL AND c.owner_login=$6 AND r.setup_grant IS NULL)
              OR (m.role='admin' AND m.grant_id=r.setup_grant))
      ELSE box_authorized(c.project_id,c.owner_login,c.role,r.id,NULL,NULL,NULL,false)
      END
)";

/// Whose machines a turn may use. Set where a project assignment's job is
/// built; `offered` decides per turn.
#[derive(Clone)]
pub(crate) struct Grant {
    app: App,
    login: String,
    project: Option<Uuid>,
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
    hardware: Option<Value>,
    tools: Vec<String>,
    holder: Option<String>,
    sleep_note: Option<String>,
    #[sqlx(flatten)]
    machine: Machine,
}

impl Grant {
    /// An authorized turn may ask for a box before the first one appears.
    pub(crate) async fn new(
        app: &App,
        login: &str,
        project: impl Into<Option<Uuid>>,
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
            project: project.into(),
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
        grant.windows = matches!(role, "ADM" | "OPS")
            || machines.iter().any(|m| m.machine.platform == "windows");
        grant.names = machines.into_iter().map(|m| m.name).collect();
        Ok(Some(grant))
    }

    /// An empty inventory does not tell us whether the caller lost access.
    async fn active(&self) -> sqlx::Result<bool> {
        let query = format!("{AUTHORITY} SELECT EXISTS(SELECT FROM authority)");
        let (active,): (bool,) = self.query(&query).fetch_one(&self.app.db).await?;
        Ok(active)
    }

    fn ops(&self) -> bool {
        self.role == "OPS"
    }

    fn query<'q, O>(
        &'q self,
        sql: &'q str,
    ) -> sqlx::query::QueryAs<'q, sqlx::Postgres, O, sqlx::postgres::PgArguments>
    where
        O: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
    {
        sqlx::query_as(sql)
            .bind(self.run)
            .bind(self.conversation)
            .bind(self.project)
            .bind(&self.login)
            .bind(&self.role)
            .bind(crate::auth::LOCAL)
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
            project: self.project,
            chat: Some(self.conversation),
            run: Some(self.run),
        }
    }

    fn caller(&self) -> Caller {
        Caller {
            app: self.app.clone(),
            run: self.run,
            conversation: self.conversation,
            project: self.project.unwrap_or_default(),
            login: self.login.clone(),
        }
    }

    /// The paired machine gets the project's test files before the command
    /// and reads them through `SF_TEST_FILES`. When it cannot, the command's
    /// output says so first.
    async fn test_files(&self, target: &Usable, device: &Machine) -> String {
        let Some(project) = self.project.filter(|_| !self.ops()) else {
            return String::new();
        };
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
                device,
                &target.name,
                &crate::test_files::Project::of(&self.app, project),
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
        self.visible_machines(true).await
    }

    async fn visible_machines(&self, inventory: bool) -> sqlx::Result<Vec<Usable>> {
        let (facts, join, sleep) = if inventory {
            ("coalesce(facts.hardware,m.observation->'hardware') hardware,
              coalesce(facts.features,ARRAY(SELECT jsonb_array_elements_text(
                  coalesce(nullif(m.observation->'tools','null'),'[]')))) tools",
             "LEFT JOIN box_features facts ON facts.machine_id=b.machine_id
              LEFT JOIN test_boxes observed ON observed.machine_id=b.machine_id",
             "CASE WHEN b.live AND NOT b.online AND device.platform IN ('windows','macos')
                   THEN box_sleep_note(observed.last_seen,observed.domain IS NOT NULL) END")
        } else {
            ("NULL::jsonb hardware, ARRAY[]::text[] tools", "", "NULL::text")
        };
        let query = format!(
            "{AUTHORITY}
             SELECT m.id,m.name,m.kind,m.revision,m.runner,m.address,
                device.platform,device.test_box,
                CASE WHEN device.test_box THEN b.paused ELSE s.paused END paused,
                s.setup_until>statement_timestamp() setup,l.id AS lease,
                {facts}, {sleep} AS sleep_note,
                CASE WHEN h.id IS NOT NULL THEN format('%s since %s UTC',
                    CASE WHEN h.run_id=a.id THEN 'This turn'
                         WHEN h.role IN ('PLN','DEV','REV','ADM','OPS') THEN h.role ELSE 'Host work' END,
                    to_char(h.taken_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI')) END holder
             FROM authority a
             JOIN dev_machines m ON m.kind<>'local' AND m.forgotten_at IS NULL
             JOIN machine_maintenance s ON s.machine_id=m.id
             LEFT JOIN box_pool b ON b.machine_id=m.id AND EXISTS(SELECT FROM pooled_machines x WHERE x.id=m.id)
             {join}
             LEFT JOIN box_leases h ON h.machine_id=b.machine_id
             LEFT JOIN box_leases l ON l.machine_id=b.machine_id AND l.run_id=a.id
                 AND l.phase = 'held'
                 AND l.heartbeat_until>statement_timestamp()
             CROSS JOIN LATERAL (
                 SELECT coalesce(b.platform,m.platform) AS platform,
                    b.machine_id IS NOT NULL AS test_box
             ) device
             LEFT JOIN dev_environments e ON e.project_id=a.project_id AND e.machine_id=m.id
             WHERE CASE WHEN b.machine_id IS NOT NULL THEN b.live
                  WHEN a.role='OPS' THEN m.address<>''
                      AND NOT EXISTS(SELECT FROM pooled_machines x WHERE x.id=m.id)
                      AND (a.project_id IS NULL OR e.machine_id IS NOT NULL)
                  ELSE e.machine_id IS NOT NULL AND (a.machine_id=m.id OR a.admin) AND
                       NOT EXISTS(SELECT FROM pooled_machines x WHERE x.id=m.id)
                  END
             ORDER BY lower(m.name)"
        );
        self.query(&query).fetch_all(&self.app.db).await
    }

    /// The first use joins the same queue as an explicit checkout.
    async fn checkout(&self, target: Usable, state: &Mutex<State>, alive: watch::Receiver<()>) -> Result<Checkout, String> {
        if !target.test_box {
            return Ok(Checkout::Ready(target));
        }
        if target.paused {
            return Err(format!("{} is paused.", target.name));
        }
        renew_checkout(self, state, alive.clone());
        if target.lease.is_some() {
            return Ok(Checkout::Ready(target));
        }
        boxes::manage::qualifies(&self.app, target.machine.id).await.map_err(|e| e.1)?;
        let name = target.name.clone();
        let caller = self.caller();
        tokio::select! {
            () = gone(alive) => Err(ENDED.into()),
            result = take(&caller, BoxArgs {
                action: "take".into(), platform: None, machine: Some(name), capabilities: vec![],
                image: None, why: Some("Machine work".into()),
                local_path: None, remote_path: None,
            }) => {
                let result = result.map_err(|e| e.1)?;
                if result["state"] == "waiting" || result["state"] == "preparing" {
                    return Ok(Checkout::Waiting(result));
                }
                self.machines().await.map_err(|_| UNAVAILABLE)?.into_iter()
                    .find(|machine| machine.machine.id == target.machine.id && machine.lease.is_some())
                    .map(Checkout::Ready)
                    .ok_or_else(|| ENDED.into())
            }
        }
    }

    async fn reservable(&self, target: &Usable) -> anyhow::Result<()> {
        let all = self.visible_machines(false).await?;
        let current = all.iter().find(|m| m.machine.id == target.machine.id
            && m.machine.revision == target.machine.revision && m.test_box == target.test_box
            && m.lease == target.lease && !m.paused);
        let current = current.ok_or_else(|| anyhow::anyhow!(ENDED))?;
        if current.setup && !current.test_box {
            return Err(crate::runner::dev::MachineBusy("A setup check is using this box.").into());
        }
        Ok(())
    }

    /// Whether a command may go on.
    async fn still(&self, target: &Usable) -> bool {
        self.visible_machines(false).await.is_ok_and(|all| {
            all.iter().any(|m| {
                m.machine.id == target.machine.id
                    && m.machine.revision == target.machine.revision
                    && m.test_box == target.test_box
                    && m.lease == target.lease
                    && !m.paused
                    && (!m.setup || m.test_box)
            })
        })
    }

    async fn record(&self, name: &str, machine: Uuid, command: &str) -> sqlx::Result<i64> {
        record(&self.app, self.run, machine, name, &detect::box_output(command)).await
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
    job.machines.as_ref().filter(|grant| {
        (matches!(job.kind.as_str(), "ask" | "build" | "sprint")
            || job.kind == "ops" && grant.ops()
            || matches!(job.kind.as_str(), "plan" | "review" | "conclusion")
            || job.verifying)
            && !job.bot_pr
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
            description: "Run a command on a machine you can use. The host connects for you; SSH does not work from here. Leave machine out to see their names. It runs in the account's home folder, with sh or on Windows PowerShell, and gets no input. Returns the exit code and the end of the output; a longer command keeps running until this turn ends. What a command starts ends with it: to keep a server up, leave its command running. Script first and choose the desktop for work a script cannot do, such as a window or dialog. On Windows, each command costs a start. Read, search, edit and run what you can in your server checkout, then group steps that need the box into one script.",
            schema: json!({"type":"object","properties":{
                "machine":{"type":"string","description":"The machine's name."},
                "command":{"type":"string","description":"A command line or a whole script."},
                "keys":{"type":"array","items":{"type":"string"},"description":"Names of your marked vault test keys. Key example api becomes SF_TEST_KEY_EXAMPLE_API for this command."},
                "admin":{"type":"boolean","description":"On Windows, work without admin and retry only the command Windows says needs it."},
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
            description: "Choose a box from the pool. Commands and Windows desktop calls check out the chosen box automatically. Use a rolling dev box for building and checking and a test box for installation tests. Either works for both. Prefer a box without special hardware when the task can use either. It needs no assignment, approval or message to another role and changes no dev setting. take waits for the first compatible free box. Use run_on_machine for work that needs the box, and group related Windows steps into one script. On Windows, work without admin and retry only the command Windows says needs it. send copies this working copy with uncommitted changes to ~/work. Use push and pull for a single file, and capture for a picture of a linked VM’s screen. A turn can check out several boxes. If a box is busy, you can work on another or return one while you wait. The server tries to remove staged project files from dev boxes. It restores the snapshot on test boxes. Only changes in the working copy sent to the box are saved automatically, so pull everything else, including build output, before you return the box. Send the commands and checks for a snapshot update to DevOps through the existing role message thread.",
            schema: json!({"type":"object","properties":{
                "action":{"type":"string","enum":["list","take","send","push","pull","capture","release"]},
                "machine":{"type":"string","description":"The box name. Take defaults to the first free match. Send and release default to your most recent checkout."},
                "local_path":{"type":"string","description":"For push or pull: path relative to the project working copy. Pull creates a new file."},
                "remote_path":{"type":"string","description":"For push or pull: file path on the box, absolute or relative to the account’s home."},
                "platform":{"type":"string","enum":["linux","macos","windows"]},
                "capabilities":{"type":"array","items":{"type":"string"},"description":"Required tools or hardware for take, such as rust, dedicated-gpu, revit-2027 or a listed card name."},
                "image":{"type":"string","enum":["fresh","ready"],"description":"Compatibility for older snapshots. Omit for the pool default."},
                "why":{"type":"string","description":"For take: describe this batch in one line."}
            },"required":["action"],"additionalProperties":false}),
        },
    ];
    if windows {
        specs.push(Spec {
            name: DESKTOP,
            description: "Script first with run_on_machine and choose the signed-in desktop when a script cannot do the work, such as a window, dialog or graphics card. See and use a Windows desktop: screenshots with numbered controls, clicks, typing, keys, waiting, and Python for the rest. Leave tool out once to read what each tool takes. observe first, then act on what it shows. One run holds a desktop at a time.",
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
    machine: Uuid,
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

enum Checkout {
    Ready(Usable),
    Waiting(Value),
}

#[derive(Default)]
struct State {
    /// Each call's first answer, by call id.
    answers: HashMap<String, Reply>,
    started: Vec<Arc<Started>>,
    beating: bool,
    /// Open desktops by machine.
    desktops: HashMap<Uuid, desktop::Session>,
    /// Wait for the first command's Windows folder repair and cleanup.
    windows_checkouts: HashMap<Uuid, Arc<tokio::sync::Mutex<bool>>>,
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
    admin: bool,
    #[serde(default)]
    machine: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    keys: Vec<String>,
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
    why: Option<String>,
    local_path: Option<String>,
    remote_path: Option<String>,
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
            (RUN, None) if self.grant.project.is_none() => "Looking up server machines".into(),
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
                DESKTOP => desktop::call(&grant, &state, alive, args).await,
                BOX => test_box(&grant, &state, alive, args).await,
                _ => no(UNAVAILABLE),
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

fn listing(grant: &Grant, all: &[Usable]) -> String {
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
    let scope = if grant.project.is_none() {
        "This server's"
    } else {
        "This project's"
    };
    format!("{scope} machines: {}.", names.join(", "))
}

fn inventory_listing(grant: &Grant, all: &[Usable]) -> String {
    let mut text = listing(grant, all);
    for machine in all {
        let mut details = Vec::new();
        if let Some(hardware) = &machine.hardware {
            details.push(format!("hardware {}", hardware));
        }
        if !machine.tools.is_empty() {
            details.push(format!("tools {}", machine.tools.join(", ")));
        }
        if let Some(note) = &machine.sleep_note {
            details.push(note.clone());
        } else if let Some(holder) = &machine.holder {
            details.push(format!("held by {holder}"));
        } else if machine.test_box && !machine.paused && !machine.setup {
            details.push("free".into());
        }
        if !details.is_empty() {
            text.push_str(&format!("\n{} · {}", machine.name, details.join(" · ")));
        }
    }
    detect::box_output(&text)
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
        let empty = if grant.ops() {
            "No machines are available yet."
        } else {
            "No machines are available yet. Use test_box to wait for one."
        };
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
        return yes(inventory_listing(grant, &all));
    }
    let Some(at) = all.iter().position(|m| m.name.eq_ignore_ascii_case(name)) else {
        return no(format!("No such machine here. {}", listing(grant, &all)));
    };
    let admin = args.admin && all[at].machine.platform == "windows";
    let command = args.command.unwrap_or_default();
    let wait = args.wait_seconds.unwrap_or(FIRST_WAIT);
    if command.trim().is_empty() || wait > MAX_WAIT {
        return no(RUN_FIELDS);
    }
    if command.len() > MAX_COMMAND || command.contains('\0') {
        return no(LONG);
    }
    let target = match grant.checkout(all.swap_remove(at), state, alive.clone()).await {
        Ok(Checkout::Ready(target)) => target,
        Ok(Checkout::Waiting(reply)) => return yes(scrub::scrub_owned(reply.to_string())),
        Err(why) => return no(why),
    };
    let keys = if args.keys.is_empty() {
        Vec::new()
    } else {
        if !target.test_box || args.keys.len() > 16 {
            return no("Use up to 16 test keys on a pool box.");
        }
        let Some(vault) = crate::vault::get() else {
            return no("The vault is unavailable.");
        };
        match vault.box_keys(&grant.login, grant.project, &args.keys).await {
            Ok(keys) => keys,
            Err(error) => return no(error),
        }
    };
    let (name, machine) = (target.name.clone(), target.machine.id);
    let Ok(id) = grant.record(&name, machine, &command).await else {
        return no(UNAVAILABLE);
    };
    let Ok(log) = Log::with_keys(&keys) else {
        finish(&grant.app, id, "refused", None).await;
        return no(UNAVAILABLE);
    };
    let (stop, mut stopped) = watch::channel(false);
    let (end, ended) = watch::channel(None);
    let started = Arc::new(Started {
        id,
        name,
        machine,
        log,
        ended,
        stop,
    });
    let checkout = {
        let mut state = state.lock().unwrap();
        state.started.push(started.clone());
        (target.machine.platform == "windows").then(|| {
            state.windows_checkouts.entry(target.lease.unwrap_or(machine)).or_default().clone()
        })
    };
    let task = (grant.clone(), started.clone());
    // From here the command has a life of its own: a harness that gives up
    // on this call still finds it with `machine_output`.
    tokio::spawn(async move {
        let (grant, started) = task;
        let _using = if target.test_box {
            Some(boxes::lease::using(machine).await)
        } else {
            None
        };
        let ready = tokio::select! {
            biased;
            _ = stopped.wait_for(|s| *s) => None,
            () = gone(alive.clone()) => None,
            result = connect(&grant, &target, command) => Some(result),
        };
        let (cmd, script, _held, device) = match ready {
            Some(Ok(ready)) => ready,
            refused => {
                let (state, why) = match refused {
                    Some(Err(why)) => ("refused", why),
                    _ => {
                        ("stopped", ENDED.into())
                    }
                };
                started.log.finish();
                finish(&grant.app, started.id, state, None).await;
                let _ = end.send(Some(Ending::Refused(why)));
                return;
            }
        };
        // A test box has its own connection: Tailscale SSH.
        let state = &grant.app.cfg.state;
        let granted = device.granted(state);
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
        let work = grant.project.map(crate::runner::boxes::short);
        let options = WindowsCommand { admin, checkout: checkout.as_deref(), work: work.as_deref() };
        let how = remote::run_as(cmd, &target.machine.platform, &script, &started.log, &keys, stop, options)
            .await
            .unwrap_or(End::NotStarted(Fault::NoAnswer));
        started.log.finish();
        let (kind, code) = match how {
            End::Exited(code) => ("exited", Some(code)),
            End::NotStarted(Fault::NoAnswer) | End::ReadTimeout | End::Unread => ("unanswered", None),
            End::NotStarted(_) => ("refused", None),
            End::Lost => ("lost", None),
            End::Stopped => ("stopped", None),
        };
        finish(&grant.app, started.id, kind, code).await;
        if target.test_box && matches!(how, End::Lost | End::Stopped) {
            grant.caller().unseen(machine).await;
        }
        drop(_held);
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
        Machine,
    ),
    String,
> {
    let name = &target.name;
    let connection_problem = |error: anyhow::Error| {
        let detail = error.to_string();
        if detail == TAILNET_OFFLINE && let Some(note) = &target.sleep_note {
            return note.clone();
        }
        format!("The host cannot use {name} now. {detail}")
    };
    if target.paused {
        return Err(format!("{name} is paused."));
    }
    if target.test_box && target.machine.platform != "windows" {
        if target.lease.is_none() || !grant.still(target).await {
            return Err(format!("Take {name} first. This run does not hold it."));
        }
        let state = &grant.app.cfg.state;
        let device = target.machine.pool_connection(&grant.app.db, state).await.map_err(|_| UNAVAILABLE)?;
        let requested = device.as_ref().map_or(target.machine.id, |device| device.id);
        let held = reserve_for_work(grant, target, requested, !command.is_empty()).await?;
        let (cmd, device, layer) = if let Some(device) = device {
            let prefix = if command.is_empty() { String::new() } else { grant.test_files(target, &device).await };
            (device.connect(state).await.map_err(connection_problem)?, device, prefix)
        } else {
            let (box_target, layer) = grant.caller().connection(target.machine.id).await.map_err(|e| e.1)?;
            (crate::runner::boxes::connect(&box_target).await.map_err(|_| UNAVAILABLE)?, target.machine.clone(), layer)
        };
        if !grant.still(target).await {
            return Err(ENDED.into());
        }
        return Ok((cmd, layer + &checkout_environment(target, &command) + &command, Some(held), device));
    }
    let state = &grant.app.cfg.state;
    let device = if target.test_box {
        target.machine.pool_connection(&grant.app.db, state).await.map_err(|_| UNAVAILABLE)?
    } else if target.machine.platform == "windows" {
        target.machine.connected(state).then(|| target.machine.clone())
    } else {
        Some(target.machine.clone())
    };
    let device = device.ok_or_else(|| {
        format!("No approved connection to {name}. DevOps proposes it for the server owner to approve.")
    })?;
    let held = reserve_for_work(grant, target, device.id, !command.is_empty()).await?;
    // A formerly private device may have become a box since lookup.
    if (held.shared() && target.machine.platform == "linux" && !grant.ops())
        || !grant.still(target).await
    {
        return Err(ENDED.into());
    }
    let cmd = device.connect(state).await.map_err(connection_problem)?;
    let prefix = if command.is_empty() {
        String::new()
    } else {
        grant.test_files(target, &device).await
    };
    if !grant.still(target).await
        || (!prefix.is_empty()
            && device
                .preflight(&grant.app.cfg.state)
                .await
                .is_err())
    {
        return Err(ENDED.into());
    }
    Ok((cmd, prefix + &checkout_environment(target, &command) + &command, Some(held), device))
}

async fn reserve_for_work(
    grant: &Grant, target: &Usable, device: Uuid, started: bool,
) -> Result<boxes::exclusion::Check, String> {
    boxes::exclusion::reserve_command(&grant.app, device, grant.run, started, || {
        grant.reservable(target)
    }).await.map_err(|e| e.to_string())
}

fn checkout_environment(target: &Usable, command: &str) -> String {
    let Some(lease) = target.lease.filter(|_| !command.is_empty()) else { return String::new(); };
    match target.machine.platform.as_str() {
        "windows" => format!("$env:TEMP = Join-Path $env:USERPROFILE '.sf/checkout-{lease}'\n$env:TMP = $env:TEMP\n$env:TMPDIR = $env:TEMP\n[void][IO.Directory]::CreateDirectory($env:TEMP)\n"),
        "macos" => format!("export TMPDIR=\"$HOME/.sf/checkout-{lease}\"; mkdir -p -- \"$TMPDIR\"; export TMP=\"$TMPDIR\" TEMP=\"$TMPDIR\"\n"),
        _ => String::new(),
    }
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
    let answered = matches!(ending, Some(Ending::Ran { how: End::Exited(_) | End::Lost | End::Stopped, .. }));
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
            End::ReadTimeout => {
                ok = false;
                format!("{name} did not confirm receipt of the command within 30 seconds. The command did not run.")
            }
            End::Unread => {
                ok = false;
                format!("The connection to {name} closed before it confirmed receipt of the command. The command did not run.")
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

fn renew_checkout(grant: &Grant, state: &Mutex<State>, alive: watch::Receiver<()>) {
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
    if matches!(args.action.as_str(), "push" | "pull" | "capture") {
        return files::call(grant, state, alive, args).await;
    }
    renew_checkout(grant, state, alive.clone());
    let caller = grant.caller();
    let result = match args.action.as_str() {
        "list" => caller.handle(Request::List).await,
        "take" => tokio::select! {
            result = take(&caller, args) => result,
            () = gone(alive) => return no(ENDED),
        },
        "send" => caller.handle_on(Request::Put, args.machine.as_deref()).await,
        "release" => {
            // Nothing of this run goes on there once the box is given back.
            match caller.selected_recent(args.machine.as_deref()).await {
                Err(_) => caller.withdraw_waiting(args.machine.as_deref()).await,
                Ok(machine) => {
                    quiet(state, machine).await;
                    caller.release_on(Some(machine)).await
                }
            }
        }
        _ => return no(BOX_FIELDS),
    };
    match result {
        Ok(value) => yes(scrub::scrub_owned(value.to_string())),
        Err(e) if e.0.is_client_error() => no(e.1),
        Err(_) => no(UNAVAILABLE),
    }
}

/// End this turn's commands on the box it is returning.
async fn quiet(state: &Mutex<State>, machine: Uuid) {
    let running = {
        let mut state = state.lock().unwrap();
        state.desktops.remove(&machine);
        state.started.clone()
    };
    for started in running.iter().filter(|s| s.machine == machine) {
        let _ = started.stop.send(true);
        let mut ended = started.ended.clone();
        let _ = ended.wait_for(Option::is_some).await;
    }
}

/// Stay with the same request until the host grants it or reports a
/// blocker. Subscribe before looking so a fast grant cannot be missed.
async fn take(caller: &Caller, args: BoxArgs) -> crate::Api<Value> {
    let mut key = Uuid::new_v4();
    let mut changes = caller.app.events.subscribe();
    let mut shown = None;
    let began = tokio::time::Instant::now();
    loop {
        let result = caller
            .handle(Request::Take {
                name: args.machine.clone(),
                image: args.image.clone(),
                platform: args.platform.clone(),
                capabilities: args.capabilities.clone(),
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
        if let Some(message) = result["message"].as_str().filter(|s| Some(*s) != shown.as_deref()) {
            let message = detect::box_output(message);
            let _ = sqlx::query("UPDATE runs SET progress=$2 WHERE id=$1 AND status='running' AND machine_wait_since IS NULL")
                .bind(caller.run).bind(&message).execute(&caller.app.db).await;
            caller.app.private_changed_in(&caller.login, crate::changes::What::of(caller.run));
            shown = Some(message);
        }
        let report_after = Duration::from_secs(6);
        if began.elapsed() >= report_after {
            let mut result = result;
            let detail = result["message"].as_str().unwrap_or("Waiting for the requested box.");
            result["message"] = json!(format!("{detail} Use the release action with the box name to withdraw this request. You can take another box while you wait."));
            return Ok(result);
        }
        let wait = report_after.checked_sub(began.elapsed()).filter(|d| !d.is_zero()).unwrap_or(BEAT);
        let _ = tokio::time::timeout(wait, changes.recv()).await;
    }
}

#[cfg(test)]
mod tests;
