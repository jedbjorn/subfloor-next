//! An agent runs one operation at a time with `sc ops` ([`Desk`]), and
//! DevOps writes to a project's ADM with `sc message`. Only the original turn
//! with a current grant can apply one. Effects and partial receipts commit
//! together, so a lost answer cannot repeat them.
mod audit;
mod command;
mod context;
mod fleet;
mod folders;
mod machines;
mod message;
mod pool;
mod server;
#[cfg(test)]
mod tests;
mod upkeep;
mod work;

use super::boxes::manage;
use super::{
    HERE, LOCAL, Pause, Registration, Tx, attach, lock_admin, pause, requests,
    settings::{self, Settings},
    setup,
};
use crate::{
    Api, App, bad, conflict, denied,
    marks::{self, Acting, Args},
    runner::{
        self, baseline,
        dev::{self, Machine, Target},
    },
};
use command::{Action, Proposal, Who};
use context::{Choice, Project, Registered, Request};
pub(crate) use context::{Context, reference, snapshot};
use serde_json::{Value, json};
use server::{Handles, Known};
use std::sync::Arc;
use tokio::sync::{Mutex, watch};
use uuid::Uuid;

pub(crate) struct Receipt {
    pub answer: String,
    pub blocked: bool,
    /// How much of `answer` the host wrote, in UTF-16 code units as the
    /// browser counts them. The rest is the model's own answer.
    pub receipts: usize,
}

/// What one request has done so far: host receipts, then the final answer.
#[derive(Default)]
pub(crate) struct Ledger {
    pub taken: bool,
    receipts: String,
    blocked: bool,
}

impl Ledger {
    /// Go on after a restart or a pause with what was saved by then.
    pub fn from_saved(receipts: Option<String>) -> Self {
        Self {
            taken: receipts.is_some(),
            receipts: receipts.unwrap_or_default(),
            ..Self::default()
        }
    }
    pub fn receipts(&self) -> &str {
        &self.receipts
    }
    /// A host-side stop, such as a model that cannot be reached.
    pub fn stop(&mut self, reason: &str) {
        self.receipts = join(&self.receipts, reason);
        self.blocked = true;
    }
    /// The receipts above the model's own `answer`.
    pub fn receipt(&self, answer: &str) -> Receipt {
        Receipt {
            answer: join(&self.receipts, answer),
            blocked: self.blocked,
            receipts: units(&self.receipts),
        }
    }
}

fn join(first: &str, second: &str) -> String {
    match (first.is_empty(), second.is_empty()) {
        (true, _) => second.into(),
        (_, true) => first.into(),
        _ => format!("{first}\n\n{second}"),
    }
}

pub(crate) fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

const SETTINGS_MOVED: &str = "The dev settings changed. Refresh and retry the setup request.";
const MACHINE_MOVED: &str = "The machine changed. Refresh the server inventory.";

fn stale() -> crate::ApiError {
    conflict("The assignment, access or dev settings changed. Refresh and retry the setup request.")
}
fn problem(e: anyhow::Error) -> crate::ApiError {
    conflict(&e.to_string())
}

struct Session<'a> {
    app: &'a App,
    run: Uuid,
    login: String,
    who: Who,
    /// A person asked for this, not a role, a test box or a machine request.
    asked: bool,
    setup_from_role: bool,
    project: Option<Project>,
    request: Option<Request>,
    stop: watch::Receiver<bool>,
    taken: bool,
    // Unlike taken (the entire turn), this covers just this operation.
    started: bool,
    retried: bool,
    /// The server owner sent this request from the server itself.
    loopback: bool,
    /// Receipts from earlier steps of this request.
    earlier: String,
    answer: String,
}

/// The latest receipts of a long request, within a bounded prompt.
pub(crate) fn recent(receipts: &str) -> String {
    const KEEP: usize = 48 * 1024;
    if receipts.len() <= KEEP {
        return receipts.to_owned();
    }
    let start = receipts.ceil_char_boundary(receipts.len() - KEEP);
    format!("[Earlier receipts omitted]\n{}", &receipts[start..])
}

/// The word that only shows the inventory.
const INVENTORY: &str = "inventory";

/// `sc ops` of one turn, and the `sc message` of DevOps: the inventory the
/// agent saw last and what the turn did so far.
#[derive(Clone)]
pub(crate) struct Desk {
    app: App,
    run: Uuid,
    who: Who,
    word: &'static str,
    stop: watch::Receiver<bool>,
    state: Arc<Mutex<State>>,
}

struct State {
    /// None when it could not be read again after the last operation.
    context: Option<Context>,
    ledger: Ledger,
}

impl Desk {
    pub(crate) fn new(
        app: &App,
        context: Context,
        ledger: Ledger,
        stop: watch::Receiver<bool>,
    ) -> Self {
        Self {
            app: app.clone(),
            run: context.run,
            who: context.who,
            word: "ops",
            stop,
            state: Arc::new(Mutex::new(State {
                context: Some(context),
                ledger,
            })),
        }
    }

    /// The same turn's messages to a project's ADM.
    pub(crate) fn messages(&self) -> Self {
        Self {
            word: "message",
            ..self.clone()
        }
    }

    /// What the turn did, once it is over.
    pub(crate) async fn ledger(&self) -> Ledger {
        std::mem::take(&mut self.state.lock().await.ledger)
    }

    async fn run(&self, mut args: Args, words: String) -> Result<String, String> {
        let unclear = |why| marks::unclear(why, self.word);
        let mut state = self.state.lock().await;
        let action = if self.word == "message" {
            let letter = crate::messages::Letter::read(&mut args).map_err(unclear)?;
            Some(Action::Message {
                thread: match letter.thread {
                    None if letter.to.is_none() => {
                        crate::messages::woken_on(&self.app, self.run).await
                    }
                    thread => thread,
                },
                to: letter.to,
                kind: letter.kind,
                body: letter.body,
            })
        } else if words == INVENTORY {
            None
        } else {
            Some(Action::read(&mut args).map_err(unclear)?)
        };
        let before = state.context.take();
        let Some(action) = action else {
            self.look(&mut state).await?;
            let now = state.context.as_ref().map(|c| c.data.to_string());
            return Ok(now.unwrap_or_default());
        };
        let context = match before {
            Some(context) => context,
            None => {
                self.look(&mut state).await?;
                state.context.take().ok_or(marks::ENDED)?
            }
        };
        let seen = context.data.clone();
        let done = step(
            &self.app,
            context,
            action,
            &format!("sc {} {words}", self.word),
            &self.stop,
            &mut state.ledger,
        )
        .await;
        // Whether it worked is not known: the turn goes on after the restart.
        if done.is_err() && crate::resume::stopping() {
            return done;
        }
        // A failure is an answer too: whoever asks again wants to read it.
        let said = done.unwrap_or_else(|why| format!("This did not work. {why}"));
        Ok(match self.look(&mut state).await {
            Ok(()) => match state.context.as_ref().and_then(|c| news(&seen, &c.data)) {
                Some(news) => format!("{said}\n\nChanged in the inventory\n{news}"),
                None => said,
            },
            Err(why) => format!("{said}\n\nThe inventory could not be read again. {why}"),
        })
    }

    async fn look(&self, state: &mut State) -> Result<(), String> {
        // A project's machine can change during the turn, also by this turn.
        let synced = sqlx::query(
            "UPDATE runs r SET machine_id=p.machine_id,environment_revision=p.environment_revision
             FROM conversations c JOIN projects p ON p.id=c.project_id
             WHERE r.id=$1 AND c.id=r.conversation_id AND r.status='running'",
        )
        .bind(self.run)
        .execute(&self.app.db)
        .await;
        synced.map_err(|e| crate::ApiError::from(e).1)?;
        let context = context::load(&self.app, self.run, state.ledger.taken).await;
        state.context = Some(context.map_err(|e| e.1)?);
        Ok(())
    }
}

/// The parts of the inventory that are different now.
fn news(before: &Value, now: &Value) -> Option<Value> {
    let mut parts = serde_json::Map::new();
    for (key, value) in now.as_object()? {
        let old = &before[key];
        if old == value {
            continue;
        }
        // The server picture is large, so its parts count on their own.
        let part = (key == "server").then(|| news(old, value)).flatten();
        parts.insert(key.clone(), part.unwrap_or_else(|| value.clone()));
    }
    (!parts.is_empty()).then(|| parts.into())
}

impl marks::Act for Desk {
    fn word(&self) -> &'static str {
        self.word
    }

    fn help(&self) -> String {
        match (self.word, self.who) {
            ("ops", who) => command::help(who),
            (_, Who::Project) => format!(
                "sc message send ADM request|escalation|info \"TEXT\"\n{}",
                crate::messages::HELP
            ),
            _ => format!(
                "sc message send PROJECT request|escalation|info \"TEXT\"\n  To its ADM. PROJECT is its handle in the inventory.\n{}",
                crate::messages::HELP
            ),
        }
    }

    fn reads(&self, words: &[String]) -> bool {
        self.word == "ops" && command::reads(words)
    }

    fn place(&self) -> marks::Place {
        marks::Place::Receipts
    }

    fn act(&self, args: Args) -> Acting<'_> {
        let words = args.line();
        Box::pin(self.run(args, words))
    }
}

/// Apply one operation. `words` is how the agent gave it.
async fn step(
    app: &App,
    context: Context,
    action: Action,
    words: &str,
    stop: &watch::Receiver<bool>,
    ledger: &mut Ledger,
) -> Result<String, String> {
    let Context {
        run,
        login,
        project,
        inventory,
        requests,
        handles,
        loopback,
        who,
        asked,
        setup_from_role,
        ..
    } = context;
    let mut session = Session {
        app,
        run,
        login,
        who,
        asked,
        setup_from_role,
        project,
        request: None,
        stop: stop.clone(),
        taken: ledger.taken,
        started: false,
        retried: false,
        loopback,
        earlier: ledger.receipts.clone(),
        answer: String::new(),
    };
    // Said to a turn that goes on after a cut: its result is unknown.
    in_flight(app, run, Some(words)).await;
    let done = session.apply(action, inventory, requests, handles).await;
    if done.is_ok() || !crate::resume::stopping() {
        in_flight(app, run, None).await;
    }
    if let Err(e) = &done {
        if !session.answer.is_empty() {
            session.answer.push('\n');
        }
        session.answer.push_str(if e.1 == manage::REFUSED {
            manage::STALE
        } else {
            &e.1
        });
    }
    ledger.taken = session.taken;
    ledger.receipts = join(&ledger.receipts, &session.answer);
    match done {
        Ok(()) => Ok(session.answer),
        Err(_) => Err(session.answer),
    }
}

async fn in_flight(app: &App, run: Uuid, operation: Option<&str>) {
    let text = operation.map(|o| {
        crate::vault::scrub::scrub_owned(o.replace('\0', ""))
            .chars()
            .take(2048)
            .collect::<String>()
    });
    if let Err(e) = sqlx::query("UPDATE runs SET in_flight=$2 WHERE id=$1")
        .bind(run)
        .bind(text)
        .execute(&app.db)
        .await
    {
        eprintln!("Could not note the operation of {run}: {e}");
    }
}

impl Session<'_> {
    fn running(&self) -> Api<()> {
        if *self.stop.borrow() {
            return Err(conflict(
                "Host stopping. Check the last saved setup result before retrying.",
            ));
        }
        Ok(())
    }

    // Every short transaction locks the same identity and current grant.
    // The device observations, trusted install and project baseline each run
    // outside this transaction and must pass this boundary again on return.
    async fn begin(&self, choice: Option<&Choice>) -> Api<Tx<'static>> {
        self.lock(choice, !self.started).await
    }

    async fn lock(&self, choice: Option<&Choice>, check_settings: bool) -> Api<Tx<'static>> {
        self.running()?;
        let mut tx = self.app.db.begin().await?;
        sqlx::query("SET LOCAL lock_timeout='2s'")
            .execute(&mut *tx)
            .await?;
        // A reading or rename already holds the machine when it updates
        // projects. Never wait for that machine with the project locked.
        let registered = choice.and_then(|c| c.registered.as_ref());
        if let Some(m) = registered {
            let (revision, pause) = sqlx::query_as::<_, (i64, i64)>(
                "SELECT d.revision,s.pause_revision FROM dev_machines d
                 JOIN machine_maintenance s ON s.machine_id=d.id
                 LEFT JOIN box_aliases a ON a.machine_id=d.id
                 LEFT JOIN test_boxes g ON g.machine_id=coalesce(a.box_id,d.id)
                 WHERE d.id=$1 AND s.paused=$2 AND ($3::jsonb IS NULL OR
                     (g.live AND jsonb_build_object('id',g.machine_id,'peer',g.peer_id,'account',g.account,'platform',g.platform,'reset',g.reset)=$3))
                 FOR UPDATE OF d,s",
            )
            .bind(m.machine.id)
            .bind(m.paused)
            .bind(choice.and_then(|c| c.guest.as_ref()))
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(stale)?;
            if revision != m.machine.revision || pause != m.pause_revision {
                return Err(if check_settings {
                    conflict(MACHINE_MOVED)
                } else {
                    stale()
                });
            }
        }
        if let Some(p) = &self.project {
            let current = sqlx::query_scalar::<_, bool>(
                "SELECT CASE WHEN $5::bigint IS NULL THEN true ELSE p.environment_revision=$5 END
                 FROM projects p JOIN members m ON m.project_id=p.id
                 WHERE p.id=$1 AND m.login=$2 AND m.role='admin' AND m.grant_id=$3
                   AND ($5 IS NULL OR p.machine_id=$4) AND p.path=$6 FOR UPDATE OF p,m",
            )
            .bind(p.id)
            .bind(&self.login)
            .bind(p.grant)
            .bind(p.active)
            .bind(check_settings.then_some(p.environment_revision))
            .bind(&p.path)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(stale)?;
            if !current {
                return Err(conflict(SETTINGS_MOVED));
            }
        }
        if let Some(q) = &self.request {
            if self.project.is_none() {
                lock_admin(&mut tx, q.project, &self.login).await?;
            }
            sqlx::query(
                "SELECT project_id FROM machine_requests WHERE project_id=$1 AND revision=$2
                         AND status='pending' FOR UPDATE",
            )
            .bind(q.project)
            .bind(q.revision)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(stale)?;
        }
        sqlx::query("SELECT r.id FROM runs r JOIN conversations c ON r.conversation_id=c.id
            WHERE r.id=$1 AND c.owner_login=$2 AND c.project_id IS NOT DISTINCT FROM $3
              AND r.setup_grant IS NOT DISTINCT FROM $4
              AND ((c.role IN ('ADM','OPS') AND c.project_id IS NOT NULL AND r.setup_grant IS NOT NULL)
                OR (c.role='OPS' AND c.project_id IS NULL AND r.setup_grant IS NULL AND c.owner_login=$5))
              AND r.kind='ask' AND r.status='running' AND NOT r.cancel_requested AND NOT r.interrupted
              AND r.job_parent IS NULL AND NOT r.job_follow_up AND r.setup_taken=$6 FOR UPDATE OF r FOR SHARE OF c")
            .bind(self.run).bind(&self.login).bind(self.project.as_ref().map(|p|p.id))
            .bind(self.project.as_ref().map(|p|p.grant)).bind(LOCAL).bind(self.taken)
            .fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
        let project = self
            .project
            .as_ref()
            .map(|p| p.id)
            .or_else(|| self.request.as_ref().map(|q| q.project));
        if let (Some(m), Some(pid)) = (registered, project) {
            let assignment = sqlx::query_as::<_, (Uuid, i64)>(
                "SELECT assignment_id, revision FROM dev_environments
                 WHERE project_id=$1 AND machine_id=$2 FOR UPDATE",
            )
            .bind(pid)
            .bind(m.machine.id)
            .fetch_optional(&mut *tx)
            .await?;
            let saved = choice.and_then(|c| c.settings.as_ref());
            if assignment.map(|a| a.0) != saved.map(|s| s.assignment_id) {
                return Err(stale());
            }
            if check_settings && assignment.map(|a| a.1) != saved.map(|s| s.revision) {
                return Err(conflict(SETTINGS_MOVED));
            }
        }
        if let Some(t) = choice.and_then(|c| c.trust.as_ref()) {
            t.current(&self.app.cfg.state).map_err(problem)?
        }
        self.running()?;
        Ok(tx)
    }

    async fn commit(&mut self, mut tx: Tx<'_>, detail: &str) -> Api<()> {
        let answer = if self.answer.is_empty() {
            detail.into()
        } else if detail.is_empty() {
            self.answer.clone()
        } else {
            format!("{}\n{detail}", self.answer)
        };
        // Everything saved while the request runs is the host's receipt.
        let saved = join(&self.earlier, &answer);
        sqlx::query(
            "UPDATE runs SET setup_taken=true,answer=$2,
             context_stats=context_stats||jsonb_build_object('receipt',$3::int) WHERE id=$1",
        )
        .bind(self.run)
        .bind(&saved)
        .bind(units(&saved) as i32)
        .execute(&mut *tx)
        .await?;
        if let Some(p) = &self.project {
            // The next step starts from the current project, including
            // changes made while this step was running.
            sqlx::query(
                "UPDATE runs r SET machine_id=p.machine_id,environment_revision=p.environment_revision
                 FROM projects p WHERE r.id=$1 AND p.id=$2",
            )
            .bind(self.run)
            .bind(p.id)
            .execute(&mut *tx)
            .await?;
        }
        self.running()?;
        tx.commit().await?;
        self.taken = true;
        self.started = true;
        self.answer = answer;
        self.app.changed();
        Ok(())
    }

    async fn apply(
        &mut self,
        action: Action,
        inventory: Vec<Choice>,
        requests: Vec<(String, Request)>,
        handles: Handles,
    ) -> Api<()> {
        let result = self
            .perform(action.clone(), &inventory, &requests, &handles)
            .await;
        let Err(refusal) = result else { return Ok(()) };
        let box_refusal = refusal.1 == manage::REFUSED
            || matches!(action, Action::TestBox { .. })
                && refusal.1.starts_with("Refresh the test box.");
        if self.started
            || !(box_refusal || matches!(refusal.1.as_str(), SETTINGS_MOVED | MACHINE_MOVED))
        {
            return Err(refusal);
        }

        // Resolve the original handle in a new picture, never a new choice
        // from the model. Request handles still refer to the original grant.
        let fresh = self.refresh().await?;
        if let Some(target) = action.target() {
            let old = inventory
                .iter()
                .find(|c| c.handle == target)
                .ok_or_else(stale)?;
            let new = old.refreshed(self.app, &fresh.inventory).await?;
            // Some box predicates also refuse a lease or the wrong state.
            // A refusal alone isn't proof that the revision moved.
            if box_refusal && old.box_revision(&handles) == new.box_revision(&fresh.handles) {
                return Err(refusal);
            }
            if refusal.1 == MACHINE_MOVED && old.machine_revision() == new.machine_revision() {
                return Err(refusal);
            }
        }
        self.request = None;
        self.perform(action, &fresh.inventory, &requests, &fresh.handles)
            .await
    }

    async fn refresh(&mut self) -> Api<Context> {
        self.retried = true;
        let fresh = context::load(self.app, self.run, self.taken).await?;
        if fresh.who != self.who
            || fresh.login != self.login
            || fresh.asked != self.asked
            || fresh.setup_from_role != self.setup_from_role
        {
            return Err(denied());
        }
        if let Some(p) = &mut self.project {
            let current = fresh.project.as_ref().ok_or_else(stale)?;
            if p.id != current.id
                || p.grant != current.grant
                || p.active != current.active
                || p.path != current.path
            {
                return Err(stale());
            }
            p.environment_revision = current.environment_revision;
        }
        Ok(fresh)
    }

    async fn perform(
        &mut self,
        action: Action,
        inventory: &[Choice],
        requests: &[(String, Request)],
        handles: &Handles,
    ) -> Api<()> {
        if matches!(self.who, Who::Adm { .. })
            && !self.asked
            && !action.repairs_box()
            && !(self.setup_from_role && action.adm_setup())
        {
            return Err(denied());
        }
        if !action.allowed(self.who) {
            return Err(denied());
        }
        // What can be undone needs no one's word. The rest is the server owner's
        // own request, or their answer to a question.
        if self.who == Who::Server && !self.asked && !action.undoable() {
            return self
                .note("Not done: this cannot be undone, so it needs the server owner's own word. Ask the server owner, or say what you would do.")
                .await;
        }
        if let Action::Message {
            to,
            kind,
            body,
            thread,
        } = action
        {
            return self.message(to, kind, body, thread, handles).await;
        }
        if let Action::AddProject { folder } = action {
            return self.add_project(&folder, &handles.projects).await;
        }
        let action = match self.fleet(action, inventory, handles).await {
            Ok(done) => return done,
            Err(action) => *action,
        };
        if let Action::Offer { request, .. } | Action::Block { request, .. } = &action {
            self.request = Some(server::named(requests, request)?.clone());
        }
        if let Action::Merging { deploys } = action {
            return self.merging(deploys).await;
        }
        if matches!(
            action,
            Action::Request { .. } | Action::Cancel | Action::Block { .. }
        ) {
            return self.request_change(action).await;
        }
        let target = action.target().ok_or_else(denied)?;
        let mut choice = inventory
            .iter()
            .find(|c| c.handle == target)
            .cloned()
            .ok_or_else(|| server::gone(target))?;
        // Visibility for repairs is not a grant to configure a dev target.
        if self.who == (Who::Adm { owner: false }) && choice.pooled && choice.settings.is_none() {
            return Err(conflict(
                "Use run_on_machine for shared box work and sc ops setup to attach it for saved checks.",
            ));
        }
        if matches!(action, Action::Wait { .. }) {
            return self.wait(&choice).await;
        }
        // Discovery may predate the first use of a separately approved SSH
        // connection. An alias cannot turn the box into a private offer.
        if choice.registered.is_none()
            && let Some(t) = &choice.trust
        {
            super::boxes::inventory::refresh(self.app).await?;
            choice.pooled = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM dev_machines d JOIN pooled_machines p ON p.id=d.id
                 WHERE d.kind='tailscale' AND lower(d.address)=lower($1))",
            )
            .bind(&t.address)
            .fetch_one(&self.app.db)
            .await?;
        }
        if matches!(action, Action::Offer { .. } | Action::Attach { .. }) && choice.pooled {
            return Err(conflict(super::SHARED_BOX));
        }
        if matches!(action, Action::Offer { .. })
            && !self.asked
            && let Some(reason) = self.not_mine(&choice).await?
        {
            return self.note(reason).await;
        }
        // An owner ADM can fulfill the project's matching outstanding
        // request in the same assignment, with all requested requirements.
        if self.project.is_some()
            && self.login == LOCAL
            && !choice.pooled
            && choice.settings.is_none()
            && matches!(action, Action::Setup(_) | Action::Attach { .. })
        {
            self.request = requests
                .iter()
                .find(|(_, q)| choice.kind() != "local" && q.platform == choice.platform())
                .map(|(_, q)| q.clone());
        }
        let mut proposed = None;
        let mut action = action;
        match &mut action {
            Action::Pause { note, .. } => {
                return self.maintenance(&choice, true, note.clone()).await;
            }
            Action::Setup(p) => {
                let project = self.project.as_ref().ok_or_else(denied)?;
                let mut tx = self.begin(Some(&choice)).await?;
                let active = settings::load(&mut tx, project.id, project.active)
                    .await?
                    .ok_or_else(stale)?
                    .0;
                if let Some(q) = &self.request {
                    p.packs.extend(q.packs.iter().cloned());
                }
                // Inactive legacy settings are hidden from ordinary loans.
                // Reuse them if the server owner explicitly resumes dev here.
                let dormant = if choice.pooled
                    && choice.settings.is_none()
                    && let Some(registered) = &choice.registered
                {
                    sqlx::query_as::<_, Settings>(
                        "SELECT * FROM project_environments WHERE project_id=$1 AND machine_id=$2 FOR UPDATE",
                    )
                    .bind(project.id)
                    .bind(registered.machine.id)
                    .fetch_optional(&mut *tx)
                    .await?
                } else {
                    None
                };
                proposed = Some(p.propose(
                    choice.platform(),
                    choice.settings.as_ref().or(dormant.as_ref()),
                    &active,
                )?);
                tx.commit().await?;
            }
            Action::Enroll { .. } if choice.handle == "local" => {
                return Err(bad(
                    "Local already belongs to this server. Use check to inspect it.",
                ));
            }
            Action::Offer { note, .. } => {
                let q = self.request.as_ref().ok_or_else(denied)?;
                if choice.kind() == "local" || q.platform != choice.platform() {
                    return Err(bad("Choose a device matching the request."));
                }
                requests::validate_note(note)?;
                dev::validate_packs(&q.packs, &q.platform)?;
            }
            _ => {}
        }
        // A test box needs no runner to resume lending. A runner check,
        // however, must never report box access as proof of pairing.
        if matches!(action, Action::Resume { .. }) && choice.pooled {
            return self.maintenance(&choice, false, String::new()).await;
        }
        if let Action::Setup(p) = action {
            self.register(&mut choice, false).await?;
            self.connect(&mut choice).await?;
            return self
                .configure(&mut choice, proposed.ok_or_else(stale)?, p)
                .await;
        }
        let inspect_only = matches!(action, Action::Check { .. } | Action::Resume { .. });
        self.inspect(&mut choice, inspect_only).await?;
        match action {
            Action::Resume { .. } => self.maintenance(&choice, false, String::new()).await,
            Action::Offer { note, .. } => self.offer(&choice, &note).await,
            Action::Attach { .. } => self.connect(&mut choice).await,
            Action::Check { .. } | Action::Enroll { .. } => Ok(()),
            _ => Err(denied()),
        }
    }

    async fn request_change(&mut self, action: Action) -> Api<()> {
        let (pid, revision) = if let Some(q) = &self.request {
            (q.project, q.revision)
        } else {
            let p = self.project.as_ref().ok_or_else(denied)?;
            (p.id, p.request_revision)
        };
        let (change, note, receipt) = match action {
            Action::Request {
                kind,
                platform,
                packs,
                note,
            } => {
                let what = if kind == "vm" { "VM" } else { "machine" };
                let receipt = format!(
                    "Requested a {platform} {what} for this project. The current dev target stays active."
                );
                (
                    requests::Action::Request {
                        kind,
                        platform,
                        packs,
                    },
                    note,
                    receipt,
                )
            }
            Action::Block { note, .. } => (
                requests::Action::Block {},
                note,
                "Recorded the setup blocker for the project admins.".into(),
            ),
            Action::Cancel => (
                requests::Action::Cancel {},
                String::new(),
                "Cancelled this project's machine request.".into(),
            ),
            _ => return Err(denied()),
        };
        let mut tx = self.begin(None).await?;
        let admins = requests::apply(&mut tx, pid, &self.login, revision, change, &note).await?;
        self.commit(tx, &receipt).await?;
        for admin in admins {
            self.app.private_changed(&admin)
        }
        Ok(())
    }

    async fn merging(&mut self, deploys: bool) -> Api<()> {
        let id = self.project.as_ref().ok_or_else(denied)?.id;
        let mut tx = self.begin(None).await?;
        if !deploys {
            let direct: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT FROM runs WHERE id=$1 AND role_message IS NULL
                    AND persons_word(id))",
            )
            .bind(self.run)
            .fetch_one(&mut *tx)
            .await?;
            if !direct {
                return Err(conflict("Ask the person to confirm directly that merging does not deploy."));
            }
        }
        crate::github::merge::save_deploys(&mut tx, id, deploys).await?;
        let receipt = if deploys {
            "Saved: merging deploys to a server here, so a finished pull request waits for your own click."
        } else {
            "Saved: merging does not deploy to a server here. Approved pull requests of sprints and mini-sprints merge once their checks pass."
        };
        self.commit(tx, receipt).await?;
        crate::github::merge::answered(self.app, id).await;
        Ok(())
    }

    async fn check_head(&self) -> Api<()> {
        let p = self.project.as_ref().ok_or_else(denied)?;
        let head = p
            .head
            .as_ref()
            .ok_or_else(|| bad("Commit the project before running its setup check."))?;
        if !baseline::still_head(&p.path, head).await {
            return Err(conflict(
                "The committed project changed. Run setup again on the current HEAD.",
            ));
        }
        Ok(())
    }
}

impl Session<'_> {
    // A save is a separate form submission. Refresh only that form, never
    // repeat enrollment, installation, or a command to recover a stale write.
    async fn settings_tx(
        &mut self,
        choice: &mut Choice,
        action: &Proposal,
        next: &mut Settings,
    ) -> Api<Tx<'static>> {
        match self.lock(Some(choice), true).await {
            Err(e) if e.1 == SETTINGS_MOVED && !self.retried => {}
            result => return result,
        }
        let fresh = self.refresh().await?;
        let current = choice.refreshed(self.app, &fresh.inventory).await?;
        choice.settings = current.settings.clone();
        let mut tx = self.lock(Some(choice), true).await?;
        let p = self.project.as_ref().ok_or_else(denied)?;
        let (active, _) = settings::load(&mut tx, p.id, p.active)
            .await?
            .ok_or_else(stale)?;
        *next = action.propose(choice.platform(), choice.settings.as_ref(), &active)?;
        Ok(tx)
    }

    async fn configure(
        &mut self,
        choice: &mut Choice,
        mut next: Settings,
        action: Proposal,
    ) -> Api<()> {
        let mut tx = self.settings_tx(choice, &action, &mut next).await?;
        let p = self.project.as_ref().ok_or_else(denied)?;
        let machine = choice.registration()?.machine.id;
        let active = action.activate || p.active == machine;
        let prior = choice.settings.as_ref().ok_or_else(stale)?;
        prior.save(&mut tx, p.id, machine, &next, active).await?;
        let (assignment, _) = settings::load(&mut tx, p.id, machine)
            .await?
            .ok_or_else(stale)?;
        let (selection, revision): (Uuid, i64) =
            sqlx::query_as("SELECT machine_id,environment_revision FROM projects WHERE id=$1")
                .bind(p.id)
                .fetch_one(&mut *tx)
                .await?;
        let state = if active {
            "is active for future work"
        } else {
            "remains inactive"
        };
        self.commit(
            tx,
            &format!("Saved the configuration. {} {state}.", choice.label()),
        )
        .await?;
        choice.settings = Some(assignment);
        let p = self.project.as_mut().ok_or_else(stale)?;
        p.active = selection;
        p.environment_revision = revision;
        let probe = match self.inspect(choice, false).await {
            Ok(probe) => probe,
            Err(error) if error.0.is_client_error() => {
                let detail = crate::vault::detect::box_output(&error.1);
                return self
                    .save_setup_result(choice, false, &format!("Verification blocked. {detail}"))
                    .await;
            }
            Err(error) => return Err(error),
        };
        self.check_head().await?;
        let p = self.project.as_ref().ok_or_else(stale)?;
        let r = choice.registration()?;
        let prior = choice.settings.as_ref().ok_or_else(stale)?;
        let plan = baseline::Proposal {
            run: self.run,
            login: self.login.clone(),
            grant: p.grant,
            project: p.id,
            path: p.path.clone(),
            head: p.head.clone().ok_or_else(stale)?,
            environment_revision: p.environment_revision,
            active: p.active,
            machine: r.machine.id,
            machine_revision: r.machine.revision,
            pause_revision: r.pause_revision,
            settings_revision: prior.revision,
            assignment_id: prior.assignment_id,
            target: choice.trust.clone(),
            probe,
            verify: next.verify.clone(),
            named_checks: next.named_checks.clone(),
            live_drive: next.live_drive.clone(),
            run_live: action.test_live(),
            packs: next.packs.clone(),
            pack_versions: next.pack_versions.clone(),
            revit_year: next.revit_year.clone(),
        };
        let proof = baseline::run(self.app, &plan, self.stop.clone())
            .await
            .map_err(problem)?;
        self.project
            .as_mut()
            .ok_or_else(stale)?
            .environment_revision = proof.environment_revision;
        let summary = if proof.passed {
            proof.summary
        } else {
            format!(
                "{}\nThe saved configuration is available for the next check.",
                proof.summary
            )
        };
        self.save_setup_result(choice, proof.passed, &summary).await
    }

    async fn save_setup_result(&mut self, choice: &Choice, passed: bool, summary: &str) -> Api<()> {
        let project = self.project.as_ref().ok_or_else(stale)?.id;
        let machine = choice.registration()?.machine.id;
        let revision = choice.settings.as_ref().ok_or_else(stale)?.revision;
        let mut tx = self.lock(Some(choice), true).await?;
        sqlx::query("UPDATE project_environments
                     SET setup_result=jsonb_build_object('passed',$4::bool,'at',now(),'revision',revision)
                     WHERE project_id=$1 AND machine_id=$2 AND revision=$3")
            .bind(project).bind(machine).bind(revision).bind(passed)
            .execute(&mut *tx).await?;
        if passed {
            self.commit(tx, summary).await
        } else {
            self.commit(tx, "").await?;
            Err(conflict(summary))
        }
    }
}
