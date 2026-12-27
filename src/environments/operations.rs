//! The model can select a single operation. Only the worker holding the
//! original turn and a current grant can apply it. Effects and partial
//! receipts commit together so a lost provider response cannot repeat them.
mod audit;
mod context;
mod fleet;
mod machines;
mod message;
mod pool;
mod reply;
mod server;
#[cfg(test)]
mod tests;
mod upkeep;
mod v1;
mod work;

use super::{
    HERE, LOCAL, PROBES, Pause, Registration, Tx, attach, lock_admin, pause, requests,
    settings::{self, Settings},
    setup,
};
use crate::{
    Api, App, bad, conflict, denied,
    runner::{
        self, baseline,
        dev::{self, Machine, Target},
    },
};
use context::{Choice, Project, Registered, Request};
pub(crate) use context::{Context, proposal, reference, snapshot};
use reply::{Action, Proposal, Who};
use serde_json::{Value, json};
use server::{Handles, Known};
use tokio::sync::watch;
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
    answer: String,
    blocked: bool,
}

pub(crate) enum Next {
    /// The model answered in prose. Nothing ran in this step.
    Answered,
    /// The operation ran and its receipt is saved.
    Applied,
    /// The step failed. Its reason is the last receipt.
    Stopped,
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
    /// Whether the last step failed.
    pub fn blocked(&self) -> bool {
        self.blocked
    }
    pub fn receipts(&self) -> &str {
        &self.receipts
    }
    /// A host-side stop, such as the step ceiling.
    pub fn stop(&mut self, reason: &str) {
        self.receipts = join(&self.receipts, reason);
        self.blocked = true;
    }
    pub fn receipt(&self) -> Receipt {
        Receipt {
            answer: join(&self.receipts, &self.answer),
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
    project: Option<Project>,
    request: Option<Request>,
    stop: watch::Receiver<bool>,
    taken: bool,
    /// The owner sent this request from the server itself.
    loopback: bool,
    /// Receipts from earlier steps of this request.
    earlier: String,
    answer: String,
}

/// The most operations one request runs, so a model that goes in circles
/// comes to an end.
pub(crate) const MAX_STEPS: usize = 200;

/// The latest receipts of a long request, within a bounded prompt.
pub(crate) fn recent(receipts: &str) -> String {
    const KEEP: usize = 48 * 1024;
    if receipts.len() <= KEEP {
        return receipts.to_owned();
    }
    let start = receipts.ceil_char_boundary(receipts.len() - KEEP);
    format!("[Earlier receipts omitted]\n{}", &receipts[start..])
}

/// Apply one step of a request. ADM and DevOps call this again with the
/// same ledger after each applied operation.
pub(crate) async fn step(
    app: &App,
    context: Context,
    final_reply: &str,
    shutdown: watch::Receiver<bool>,
    ledger: &mut Ledger,
) -> anyhow::Result<Next> {
    let Context {
        run,
        login,
        project,
        turn,
        inventory,
        requests,
        handles,
        loopback,
        who,
        asked,
        ..
    } = context;
    let mut session = Session {
        app,
        run,
        login,
        who,
        asked,
        project,
        request: None,
        stop: shutdown,
        taken: ledger.taken,
        loopback,
        earlier: ledger.receipts.clone(),
        answer: String::new(),
    };
    let result = match reply::parse(final_reply, &turn) {
        Ok(None) => {
            ledger.answer = final_reply.trim().to_owned();
            return Ok(Next::Answered);
        }
        Ok(Some(action)) => {
            // Said to a turn that goes on after a cut: its result is unknown.
            in_flight(app, run, Some(final_reply)).await;
            let done = session.perform(action, inventory, requests, handles).await;
            if done.is_ok() || !crate::resume::stopping() {
                in_flight(app, run, None).await;
            }
            done
        }
        Err(e) => Err(e),
    };
    if let Err(e) = &result {
        if !session.answer.is_empty() {
            session.answer.push('\n');
        }
        session.answer.push_str(&e.1);
    }
    ledger.taken = session.taken;
    ledger.receipts = join(&ledger.receipts, &session.answer);
    Ok(if result.is_ok() {
        Next::Applied
    } else {
        ledger.blocked = true;
        Next::Stopped
    })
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
        self.running()?;
        let mut tx = self.app.db.begin().await?;
        sqlx::query("SET LOCAL lock_timeout='2s'")
            .execute(&mut *tx)
            .await?;
        if let Some(p) = &self.project {
            sqlx::query("SELECT p.id FROM projects p JOIN members m ON m.project_id=p.id
                WHERE p.id=$1 AND m.login=$2 AND m.role='admin' AND m.grant_id=$3 AND p.machine_id=$4
                AND p.environment_revision=$5 AND p.path=$6 FOR UPDATE OF p,m")
                .bind(p.id).bind(&self.login).bind(p.grant).bind(p.active).bind(p.environment_revision)
                .bind(&p.path).fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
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
        if let Some(choice) = choice {
            if let Some(m) = &choice.registered {
                sqlx::query("SELECT d.id FROM dev_machines d JOIN machine_maintenance s ON s.machine_id=d.id
                    WHERE d.id=$1 AND d.revision=$2 AND s.pause_revision=$3 AND s.paused=$4
                    FOR UPDATE OF d,s")
                    .bind(m.machine.id).bind(m.machine.revision).bind(m.pause_revision).bind(m.paused)
                    .fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
                if let Some(pid) = self
                    .project
                    .as_ref()
                    .map(|p| p.id)
                    .or_else(|| self.request.as_ref().map(|q| q.project))
                {
                    let assignment = sqlx::query_as::<_, (Uuid, i64)>(
                        "SELECT assignment_id, revision FROM dev_environments
                         WHERE project_id=$1 AND machine_id=$2 FOR UPDATE",
                    )
                    .bind(pid)
                    .bind(m.machine.id)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if assignment
                        != choice
                            .settings
                            .as_ref()
                            .map(|s| (s.assignment_id, s.revision))
                    {
                        return Err(stale());
                    }
                }
            }
            if let Some(t) = &choice.trust {
                t.current(&self.app.cfg.state).map_err(problem)?
            }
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
            // `begin` locked the project as this turn knew it, so what differs
            // now is this operation's own work. The next step starts from it.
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
        self.answer = answer;
        self.app.changed();
        Ok(())
    }

    async fn perform(
        &mut self,
        action: Action,
        inventory: Vec<Choice>,
        requests: Vec<(String, Request)>,
        handles: Handles,
    ) -> Api<()> {
        if !action.allowed(self.who) {
            return Err(denied());
        }
        // What can be undone needs no one's word. The rest is the owner's
        // own request, or their answer to a question.
        if self.who == Who::Server && !self.asked && !action.undoable() {
            return self
                .note("Not done: this cannot be undone, so it needs the owner's own word. Ask the owner, or say what you would do.")
                .await;
        }
        if let Action::Message {
            to,
            kind,
            body,
            thread,
        } = action
        {
            return self.message(to, kind, body, thread, &handles).await;
        }
        let action = match self.server(action, &handles.projects).await {
            Ok(done) => return done,
            Err(action) => *action,
        };
        let action = match self.fleet(action, &inventory, &handles).await {
            Ok(done) => return done,
            Err(action) => *action,
        };
        let mut requests = requests.into_iter();
        if let Action::Offer { request, .. } | Action::Block { request, .. } = &action {
            self.request = Some(requests.find(|(id, _)| id == request).ok_or_else(stale)?.1);
        }
        if let Action::Merging { deploys } = action {
            return self.merging(deploys).await;
        }
        let target = match &action {
            Action::Request { .. } | Action::Cancel {} | Action::Block { .. } => {
                return self.request_change(action).await;
            }
            Action::Setup(p) => &p.target,
            Action::Wait { target }
            | Action::Check { target }
            | Action::Enroll { target }
            | Action::Attach { target }
            | Action::Offer { target, .. }
            | Action::Pause { target, .. }
            | Action::Resume { target } => target,
            _ => return Err(denied()),
        };
        let mut choice = inventory
            .into_iter()
            .find(|c| &c.handle == target)
            .ok_or_else(|| bad("Choose an available dev target from the current inventory."))?;
        if matches!(action, Action::Wait { .. }) {
            return self.wait(&choice).await;
        }
        // Discovery may predate the first use of a separately approved SSH
        // connection. An alias cannot turn the guest into a private offer.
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
                .find(|(_, q)| choice.kind() != "local" && q.platform == choice.platform())
                .map(|(_, q)| q);
        }
        let mut proposed = None;
        let mut action = action;
        match &mut action {
            Action::Pause { note, .. } => {
                return self.maintenance(&choice, true, note.clone()).await;
            }
            Action::Setup(p) => {
                let project = self.project.as_ref().ok_or_else(denied)?;
                self.check_head().await?;
                let mut tx = self.begin(Some(&choice)).await?;
                let active = settings::load(&mut tx, project.id, project.active)
                    .await?
                    .ok_or_else(stale)?
                    .0;
                if let Some(q) = &self.request {
                    p.packs.extend(q.packs.iter().cloned());
                }
                // Inactive legacy settings are hidden from ordinary loans.
                // Reuse them if the owner explicitly resumes dev here.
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
        let inspect_only = matches!(action, Action::Check { .. } | Action::Resume { .. });
        let probe = self.inspect(&mut choice, inspect_only).await?;
        match action {
            Action::Resume { .. } => self.maintenance(&choice, false, String::new()).await,
            Action::Offer { note, .. } => self.offer(&choice, &note).await,
            Action::Setup(p) => {
                self.connect(&mut choice).await?;
                self.configure(&choice, proposed.ok_or_else(stale)?, p, probe)
                    .await
            }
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
            Action::Cancel {} => (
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
    async fn configure(
        &mut self,
        choice: &Choice,
        next: Settings,
        action: Proposal,
        probe: Value,
    ) -> Api<()> {
        let p = self.project.as_ref().ok_or_else(denied)?;
        let r = choice.registration()?;
        let prior = choice.settings.as_ref().ok_or_else(stale)?;
        self.check_head().await?;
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
        if !proof.passed {
            return Err(conflict(&format!(
                "{}\nKept the current dev selection and saved checks.",
                proof.summary
            )));
        }
        self.project
            .as_mut()
            .ok_or_else(stale)?
            .environment_revision = proof.environment_revision;
        let mut tx = self.begin(Some(choice)).await?;
        sqlx::query("SELECT d.id FROM dev_machines d JOIN machine_maintenance s ON s.machine_id=d.id
            WHERE d.id=$1 AND NOT s.paused AND s.setup_until<=statement_timestamp() AND d.observation=$2")
            .bind(plan.machine).bind(&plan.probe).fetch_optional(&mut *tx).await?.ok_or_else(stale)?;
        self.check_head().await?;
        let active = action.activate || plan.active == plan.machine;
        prior
            .save(&mut tx, plan.project, plan.machine, &next, active)
            .await?;
        if let Some(t) = &choice.trust {
            t.current(&self.app.cfg.state).map_err(problem)?
        }
        let state = if active {
            "is active for future work"
        } else {
            "remains inactive"
        };
        self.commit(
            tx,
            &format!(
                "{}\nSaved the tested configuration. {} {state}.",
                proof.summary,
                choice.label()
            ),
        )
        .await
    }
}
