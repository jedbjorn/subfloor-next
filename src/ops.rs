//! Server DevOps uses the ordinary model queue. Its only workspace is a
//! fresh, tool-free snapshot. Never bind a server turn to a borrowed project.
//!
//! The server owner has the server's DevOps. Another admin of a project has
//! a DevOps of that project alone: its chats carry the project, every turn is
//! bound to the admin's current grant, and it reads and does only what
//! src/environments/operations gives such a turn.
use crate::environments::operations::MAX_STEPS;
use crate::{
    Api, App, api,
    auth::{LOCAL, LocalConnection, Operator},
    bad, conflict, connections, denied,
    environments::operations,
    history, jobs, missing,
    models::{self, Fallback, Lead, Policy},
    research,
    runner::{Job, opencode},
    skills,
};
use anyhow::Result;
use axum::{
    Json, Router,
    extract::{Extension, Query, State},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json as DbJson;
use tokio::sync::watch;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/ops", get(read))
        .route("/api/ops/runs", post(submit))
}

#[derive(Deserialize, Serialize, sqlx::FromRow, PartialEq)]
#[serde(deny_unknown_fields)]
struct Choice {
    provider: String,
    model: Option<String>,
    effort: Option<String>,
}

impl Choice {
    fn resolve(app: &App, selected: Option<Self>) -> Self {
        let mut choice = selected.unwrap_or_else(|| Self {
            provider: "codex".into(),
            model: None,
            effort: None,
        });
        if choice.provider == "codex" {
            choice.model = choice.model.or_else(|| app.cfg.model.clone());
            choice.effort = choice.effort.or_else(|| app.cfg.effort.clone());
        }
        choice
    }

    fn validate(&self) -> Api<()> {
        models::validate_lead(
            &self.provider,
            self.model.as_deref(),
            self.effort.as_deref(),
        )
    }

    fn lead(&self) -> Lead {
        Lead {
            provider: self.provider.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
        }
    }
}

impl From<Lead> for Choice {
    fn from(lead: Lead) -> Self {
        Self {
            provider: lead.provider,
            model: lead.model,
            effort: lead.effort,
        }
    }
}

/// What a new DevOps chat runs on: the owner's saved choice, or the role's
/// default models. `None` when none of those is connected.
fn usual(
    app: &App,
    saved: Option<Choice>,
    row: Option<(Lead, Option<Fallback>)>,
) -> Option<(Choice, Option<Fallback>)> {
    if saved.is_some() || !app.cfg.role_defaults() {
        return Some((Choice::resolve(app, saved), None));
    }
    row.map(|(lead, fallback)| (lead.into(), fallback))
}

/// The lead a chat goes on with, as its last turn started: a fallback that
/// stood in for one turn does not stay.
#[derive(sqlx::FromRow)]
struct Previous {
    #[sqlx(flatten)]
    lead: Choice,
    policy: Option<DbJson<Policy>>,
    /// Picked by hand for this chat.
    model_override: bool,
}

const PREVIOUS: &str = "SELECT provider,model,effort,lead_policy AS policy,model_override FROM runs
     WHERE conversation_id=$1 ORDER BY created_at DESC,id DESC LIMIT 1";

impl Previous {
    fn split(self) -> (Choice, Option<Fallback>) {
        match self.policy {
            Some(DbJson(policy)) => (policy.primary.into(), Some(policy.fallback)),
            None => (self.lead, None),
        }
    }
}

fn policy(choice: &Choice, fallback: Option<Fallback>) -> Option<DbJson<Policy>> {
    fallback.map(|fallback| {
        DbJson(Policy {
            primary: choice.lead(),
            fallback,
        })
    })
}

/// Whose DevOps this is: the server owner's, or one project's for one of its
/// admins.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Place {
    pub login: String,
    pub project: Option<Uuid>,
}

impl Place {
    pub fn server() -> Self {
        Self {
            login: LOCAL.into(),
            project: None,
        }
    }

    /// The DevOps this caller may chat with.
    async fn of(app: &App, login: String, project: Option<Uuid>) -> Api<Self> {
        match project {
            None if login != LOCAL => return Err(denied()),
            None => {}
            Some(_) if login == LOCAL => {
                return Err(bad("The server's DevOps covers every project."));
            }
            Some(id) => api::access(app, id, &login, true).await?,
        }
        Ok(Self { login, project })
    }

    /// The admin's grant a project's turn is bound to, still current.
    async fn grant(&self, tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Api<Option<Uuid>> {
        let Some(project) = self.project else {
            return Ok(None);
        };
        let grant = sqlx::query_scalar(
            "SELECT grant_id FROM members WHERE project_id=$1 AND login=$2 AND role='admin' FOR SHARE",
        )
        .bind(project)
        .bind(&self.login)
        .fetch_optional(&mut **tx)
        .await?;
        grant.map(Some).ok_or_else(denied)
    }
}

/// What started a DevOps turn. Only the owner's own request reaches what
/// cannot be undone.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Cause {
    Owner,
    /// A role's message.
    Message,
    /// An answer to a historical cleanup conversation.
    Box(Uuid),
    /// An answer to a historical machine request.
    Request,
}

impl Cause {
    fn word(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Message => "message",
            Self::Box(_) => "box",
            Self::Request => "request",
        }
    }
    fn machine(self) -> Option<Uuid> {
        match self {
            Self::Box(id) => Some(id),
            _ => None,
        }
    }
    /// What the turns of these questions were started by: an answer gives the
    /// next turn no more than the turn that asked had.
    pub async fn asked(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        answers: &[Uuid],
    ) -> sqlx::Result<Self> {
        let found = sqlx::query_as::<_, (String, Option<Uuid>)>(
            "SELECT q.started_by,q.machine_id FROM question_answers a JOIN ops_requests q ON q.run_id=a.asked_run
             WHERE a.id=ANY($1) AND q.started_by<>'owner' ORDER BY a.created_at LIMIT 1",
        )
        .bind(answers)
        .fetch_optional(&mut **tx)
        .await?;
        Ok(match found {
            None => Self::Owner,
            Some((word, machine)) => match (word.as_str(), machine) {
                ("box", Some(id)) => Self::Box(id),
                ("request", _) => Self::Request,
                _ => Self::Message,
            },
        })
    }
}

#[derive(Deserialize)]
struct Page {
    conversation_id: Option<Uuid>,
    before: Option<Uuid>,
    /// An admin's DevOps of this project. Without it, the server's.
    project: Option<Uuid>,
}

async fn read(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Query(page): Query<Page>,
) -> Api {
    let place = Place::of(&app, login, page.project).await?;
    let saved = sqlx::query_scalar::<_, Option<DbJson<Choice>>>(
        "SELECT ops_choice FROM operators WHERE login=$1",
    )
    .bind(&place.login)
    .fetch_one(&app.db)
    .await?;
    let saved = saved.map(|s| s.0);
    let standard = saved.is_none() && app.cfg.role_defaults();
    let row = if standard {
        models::defaults::seen(&app, &place.login, "OPS").await
    } else {
        None
    };
    let (choice, fallback) = usual(&app, saved, row).unzip();
    // One moment for the list and the chat: a turn that ends between two reads
    // would leave its row working, with nothing left to refresh it.
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    // Each chat carries where its latest turn stands, for the chat list:
    // its status, and whether it waits on the owner (the check_in rule).
    let chats = sqlx::query_as::<_, (Uuid, Value)>(
        "SELECT id,to_jsonb(chat) FROM (
            SELECT c.id,c.role,c.title,c.updated_at,l.status,l.paused,
                   coalesce(l.question IS NOT NULL AND NOT l.question_set_aside,false) AS question,
                   (SELECT nullif(count(*),0) FROM questions q WHERE q.conversation_id=c.id AND q.status='open') AS open_questions
            FROM conversations c LEFT JOIN LATERAL (
                SELECT r.status,r.question,r.question_set_aside,
                       coalesce(r.limited->>'choice'='close',false) AS paused FROM runs r
                WHERE r.conversation_id=c.id ORDER BY r.created_at DESC,r.id DESC LIMIT 1) l ON true
            WHERE c.owner_login=$1 AND c.role='OPS' AND c.project_id IS NOT DISTINCT FROM $3
            ORDER BY c.id IS NOT DISTINCT FROM $2 DESC,c.updated_at DESC,c.id DESC LIMIT 500
        ) chat ORDER BY updated_at DESC,id DESC",
    )
    .bind(&place.login)
    .bind(page.conversation_id)
    .bind(place.project)
    .fetch_all(&mut *tx)
    .await?;
    if let Some(cid) = page.conversation_id
        && !chats.iter().any(|(id, _)| *id == cid)
    {
        return Err(missing());
    }
    let cid = page
        .conversation_id
        .or_else(|| chats.first().map(|(id, _)| *id));
    let conversations: Vec<_> = chats.into_iter().map(|(_, chat)| chat).collect();
    let turns = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(turn) FROM (
            SELECT r.id,r.conversation_id,q.request_id,r.status,r.progress,r.cancel_requested,
                   r.created_at,r.finished_at,r.prompt,r.answer,r.kind,r.provider,r.model,r.effort,
                   r.lead_policy->'primary' AS lead,r.lead_policy->'fallback' AS fallback,
                   r.model_override,r.route_reason,r.skills,r.context_stats,q.started_by,
                   r.resume,run_ms(r.resume_at) AS resume_ms,r.limited,
                   CASE WHEN r.question IS NOT NULL THEN
                       (SELECT question FROM check_in WHERE id=r.id AND owner_login=$2) END AS question,
                   role_message_items(r.id,$2) AS role_messages,
                   answer_items(r.id) AS answers,asked_items(r.id) AS asked
            FROM runs r JOIN ops_requests q ON q.run_id=r.id
            JOIN conversations c ON c.id=r.conversation_id
            WHERE c.id=$1 AND c.owner_login=$2 AND c.role='OPS' AND c.project_id IS NOT DISTINCT FROM $4
              AND ($3::uuid IS NULL OR (r.created_at,r.id)<(
                  SELECT created_at,id FROM runs WHERE conversation_id=$1 AND id=$3))
            ORDER BY r.created_at DESC,r.id DESC LIMIT 50
        ) turn ORDER BY created_at,id",
    )
    .bind(cid)
    .bind(&place.login)
    .bind(page.before)
    .bind(place.project)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut page =
        json!({"choice":choice,"conversations":conversations,"conversation_id":cid,"turns":turns});
    if standard {
        // `choice` is the role's default, null while nothing is connected.
        page["standard"] = true.into();
        page["fallback"] = json!(fallback.flatten());
    }
    Ok(Json(page))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    request_id: Uuid,
    conversation_id: Option<Uuid>,
    prompt: String,
    choice: Option<Choice>,
    expected_choice: Option<Choice>,
    expected_default: Option<Choice>,
    #[serde(default)]
    save_choice: bool,
    /// Go back to the role's default models, for new chats too with
    /// `save_choice`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    standard: bool,
    /// An admin's DevOps of this project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<Uuid>,
}

async fn submit(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Extension(LocalConnection(loopback)): Extension<LocalConnection>,
    Json(turn): Json<Turn>,
) -> Api {
    let place = Place::of(&app, login, turn.project).await?;
    // Only the owner keeps a DevOps model of their own.
    if turn.save_choice && place.project.is_some() {
        return Err(bad("Choose a model for this chat."));
    }
    if turn.request_id.is_nil()
        || (turn.save_choice && turn.choice.is_none() && !turn.standard)
        || (turn.standard && turn.choice.is_some())
    {
        return Err(bad(
            "Supply a request ID and choose a lead before saving a default.",
        ));
    }
    let prompt = api::text(&turn.prompt, 32768)?;
    let payload = serde_json::to_vec(&turn).expect("serializable DevOps assignment");
    // Read before the owner row is locked: reading a model list writes there.
    let row = if app.cfg.role_defaults() {
        models::defaults::choice(&app, &place.login, "OPS").await
    } else {
        None
    };
    let mut tx = app.db.begin().await?;
    // One owner row serializes this private request namespace and its default.
    // Recover retries before consulting mutable model or conversation state.
    let saved = sqlx::query_scalar::<_, Option<DbJson<Choice>>>(
        "SELECT ops_choice FROM operators WHERE login=$1 FOR UPDATE",
    )
    .bind(&place.login)
    .fetch_one(&mut *tx)
    .await?;
    let grant = place.grant(&mut tx).await?;
    if let Some((id, cid, same)) = sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        "SELECT r.id,c.id,q.payload_hash=sha256($2) FROM ops_requests q
         JOIN runs r ON r.id=q.run_id JOIN conversations c ON c.id=r.conversation_id
         WHERE q.request_id=$1 AND c.owner_login=$3 AND c.role='OPS' AND c.project_id IS NOT DISTINCT FROM $4",
    )
    .bind(turn.request_id)
    .bind(&payload)
    .bind(&place.login)
    .bind(place.project)
    .fetch_optional(&mut *tx)
    .await?
    {
        if !same {
            return Err(conflict(
                "This request ID was already used for a different assignment.",
            ));
        }
        return Ok(Json(json!({"id":id,"conversation_id":cid})));
    }
    let default = usual(&app, saved.map(|s| s.0), row.clone());
    if turn
        .expected_default
        .is_some_and(|expected| default.as_ref().is_none_or(|(now, _)| expected != *now))
    {
        return Err(conflict(
            "The DevOps default changed. Check the lead before sending again.",
        ));
    }
    let mut kept = false;
    let (cid, current) = if let Some(cid) = turn.conversation_id {
        sqlx::query(
            "UPDATE conversations SET updated_at=now()
            WHERE id=$1 AND owner_login=$2 AND role='OPS' AND project_id IS NOT DISTINCT FROM $3 RETURNING id",
        )
        .bind(cid)
        .bind(&place.login)
        .bind(place.project)
        .fetch_one(&mut *tx)
        .await?;
        let previous = sqlx::query_as::<_, Previous>(PREVIOUS)
            .bind(cid)
            .fetch_one(&mut *tx)
            .await?;
        kept = previous.model_override && turn.choice.is_none() && !turn.standard;
        (cid, Some(previous.split()))
    } else {
        let title: String = prompt.lines().next().unwrap().chars().take(78).collect();
        (open(&mut tx, &place, &title).await?, default)
    };
    if turn
        .expected_choice
        .is_some_and(|expected| current.as_ref().is_some_and(|(now, _)| expected != *now))
    {
        return Err(conflict(
            "The DevOps lead changed. Check the chat before sending again.",
        ));
    }
    let custom = turn.choice.is_some();
    let connect = || bad(models::defaults::CONNECT);
    let (choice, fallback) = if turn.standard {
        if turn.save_choice {
            sqlx::query("UPDATE operators SET ops_choice=NULL WHERE login=$1")
                .bind(LOCAL)
                .execute(&mut *tx)
                .await?;
        }
        usual(&app, None, row).ok_or_else(connect)?
    } else if let Some(choice) = turn.choice {
        if turn.save_choice {
            sqlx::query("UPDATE operators SET ops_choice=$2 WHERE login=$1")
                .bind(LOCAL)
                .bind(DbJson(&choice))
                .execute(&mut *tx)
                .await?;
        }
        (Choice::resolve(&app, Some(choice)), None)
    } else {
        current.ok_or_else(connect)?
    };
    choice.validate()?;
    if custom && choice.provider == "opencode" {
        models::check_opencode(&app, &place.login, choice.model.as_deref()).await?;
    }
    let policy = policy(&choice, fallback);
    let id = queue(
        &mut tx,
        &place,
        grant,
        cid,
        prompt,
        &choice,
        custom || kept,
        policy,
        None,
    )
    .await?;
    sqlx::query(
        "INSERT INTO ops_requests(request_id,payload_hash,run_id,loopback) VALUES($1,sha256($2),$3,$4)",
    )
    .bind(turn.request_id)
    .bind(payload)
    .bind(id)
    .bind(loopback)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    // A key pasted into a DevOps chat: a server-wide finding. Unchanged.
    crate::vault::detect::seen(
        crate::vault::detect::At::new("chat message", crate::vault::detect::Direction::Person)
            .scope(crate::vault::detect::Scope {
                project: place.project,
                chat: Some(cid),
                run: Some(id),
            }),
        prompt,
    );
    app.private_changed(&place.login);
    Ok(Json(json!({"id":id,"conversation_id":cid})))
}

async fn open(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    place: &Place,
    title: &str,
) -> sqlx::Result<Uuid> {
    sqlx::query_scalar(
        "INSERT INTO conversations(owner_login,role,title,project_id) VALUES($1,'OPS',$2,$3) RETURNING id",
    )
    .bind(&place.login)
    .bind(title)
    .bind(place.project)
    .fetch_one(&mut **tx)
    .await
}

/// One queued turn. A project's is bound to its admin's grant and to the
/// project's machines as they are now, like an ADM turn that can set them up.
#[allow(clippy::too_many_arguments)]
async fn queue(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    place: &Place,
    grant: Option<Uuid>,
    chat: Uuid,
    prompt: &str,
    choice: &Choice,
    custom: bool,
    policy: Option<DbJson<Policy>>,
    message: Option<Uuid>,
) -> sqlx::Result<Uuid> {
    sqlx::query_scalar(
        "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,skills,workload,provider,model,effort,
            model_override,lead_policy,role_message,setup_grant,machine_id,environment_revision)
         SELECT $1,'ask',$2,'','',CASE WHEN $9::uuid IS NULL THEN ARRAY['manage-fleet'] ELSE ARRAY[]::text[] END,
            'question',$3,$4,$5,$6,$7,$8,$10,p.machine_id,coalesce(p.environment_revision,0)
         FROM (SELECT) one LEFT JOIN projects p ON p.id=$9 RETURNING id",
    )
    .bind(chat)
    .bind(prompt)
    .bind(&choice.provider)
    .bind(&choice.model)
    .bind(&choice.effort)
    .bind(custom)
    .bind(policy)
    .bind(message)
    .bind(place.project)
    .bind(grant)
    .fetch_one(&mut **tx)
    .await
}

/// A role message or an answer to a previous question can resume DevOps.
/// Old cleanup and request conversations retain their authority limits.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn wake(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    app: &App,
    place: &Place,
    conversation: Option<Uuid>,
    title: &str,
    prompt: &str,
    message: Option<Uuid>,
    cause: Cause,
) -> Result<Uuid> {
    // Read before the owner row is locked: reading a model list writes there.
    let row = if app.cfg.role_defaults() {
        models::defaults::choice(app, &place.login, "OPS").await
    } else {
        None
    };
    let saved = sqlx::query_scalar::<_, Option<DbJson<Choice>>>(
        "SELECT ops_choice FROM operators WHERE login=$1 FOR UPDATE",
    )
    .bind(&place.login)
    .fetch_one(&mut **tx)
    .await?;
    let grant = place
        .grant(tx)
        .await
        .map_err(|_| anyhow::anyhow!("Project access removed"))?;
    // With nothing connected the turn itself says what to connect.
    let usual = || {
        usual(app, saved.map(|s| s.0), row).unwrap_or_else(|| (Choice::resolve(app, None), None))
    };
    let mut kept = false;
    let (cid, (choice, fallback)) = match conversation {
        Some(cid) => {
            sqlx::query("UPDATE conversations SET updated_at=now() WHERE id=$1")
                .bind(cid)
                .execute(&mut **tx)
                .await?;
            let previous = sqlx::query_as::<_, Previous>(PREVIOUS)
                .bind(cid)
                .fetch_optional(&mut **tx)
                .await?;
            kept = previous.as_ref().is_some_and(|p| p.model_override);
            (cid, previous.map_or_else(usual, Previous::split))
        }
        None => (open(tx, place, title).await?, usual()),
    };
    let policy = policy(&choice, fallback);
    let id = queue(
        tx, place, grant, cid, prompt, &choice, kept, policy, message,
    )
    .await?;
    sqlx::query(
        "INSERT INTO ops_requests(request_id,payload_hash,run_id,loopback,started_by,machine_id)
         VALUES($1,sha256($2),$3,false,$4,$5)",
    )
    .bind(Uuid::new_v4())
    .bind(message.unwrap_or(id).as_bytes().as_slice())
    .bind(id)
    .bind(cause.word())
    .bind(cause.machine())
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

#[derive(sqlx::FromRow)]
struct Assignment {
    conversation_id: Uuid,
    login: String,
    project: Option<Uuid>,
    started_by: String,
    prompt: String,
    budget: i32,
    woken: bool,
    /// The owner's answers to its questions woke it.
    answered: bool,
    #[sqlx(flatten)]
    lead: Choice,
    policy: Option<DbJson<Policy>>,
    /// Its model was settled when it went on after a limit or a switch.
    settled: bool,
}

/// What a project's DevOps is for. The host decides what it reads and does.
const PROJECT: &str = "You look after the machines this project tests and builds on. You see only this project's dev machines and the shared test boxes; you know nothing about other projects, other members, other machines or how the server is set up, so say so plainly when asked. Do every step your operations cover, then say what you did. A question stays read-only.
For test work use the shared pool, even when the project uses Local. The host waits for capacity, prepares the guest and checks cleanup. No messages to other roles, dev assignment, snapshot confirmation or polling turns for shared tests. Only request a separate dev machine when the person asks for one. The project's ADM manages its saved checks and active dev selection.
Never deploy, manage billing or ask for credentials.";

pub(crate) async fn execute(app: &App, id: Uuid, mut stop: watch::Receiver<bool>) -> Result<()> {
    let Some(mut a) = sqlx::query_as::<_, Assignment>(
        "SELECT c.id AS conversation_id,c.owner_login AS login,c.project_id AS project,q.started_by,r.prompt,r.provider,r.model,r.effort,$3 AS budget,
            r.lead_policy AS policy,coalesce(r.resume IN ('limit','switch'),false) AS settled,
            r.role_message IS NOT NULL AS woken,
            EXISTS(SELECT FROM question_answers qa WHERE qa.run_id=r.id AND qa.place='woke') AS answered
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN ops_requests q ON q.run_id=r.id JOIN operators o ON o.login=c.owner_login
         WHERE r.id=$1 AND c.role='OPS' AND r.kind='ask'
           AND ((c.project_id IS NULL AND c.owner_login=$2 AND r.setup_grant IS NULL)
             OR EXISTS(SELECT FROM members m WHERE m.project_id=c.project_id AND m.login=c.owner_login
                AND m.role='admin' AND m.grant_id=r.setup_grant))",
    )
    .bind(id)
    .bind(LOCAL)
    .bind(crate::compaction::HISTORY_BYTES)
    .fetch_optional(&app.db)
    .await?
    else {
        anyhow::bail!("Project access removed")
    };
    let login = a.login.clone();
    let login = login.as_str();
    let server = a.project.is_none();
    let profile = connections::profile(app, login).await?;
    // After a cut the saved receipts say what is done, and the note says what
    // may be half done.
    let cut = crate::resume::load(app, id).await?;
    if let Some(DbJson(policy)) = a.policy.take()
        && !a.settled
        && cut.is_none()
    {
        let home = profile.as_deref();
        let Some(lead) = models::reserve::route(app, id, login, home, policy).await? else {
            return Ok(());
        };
        a.lead = lead.into();
    }
    if !models::defaults::reachable(app, login, profile.as_deref(), &a.lead.lead()).await {
        // Keep the original goal available when the owner returns after login.
        let mut ledger = operations::Ledger::default();
        ledger.stop(&format!(
            "No operation ran. Connect {} on this server in Settings → Connections, then ask DevOps to continue here.",
            a.lead.provider
        ));
        return finish(app, id, ledger.receipt()).await;
    }
    let (history, mut stats) = history::replay(app, id, a.conversation_id, a.budget).await?;
    // Only the person's own words select public guide excerpts.
    let docs = if a.woken || a.answered || a.started_by != "owner" {
        None
    } else {
        crate::doc_context::prepare(app, id, "OPS", &a.prompt).await?
    };
    // Messages from admins that woke no one, and threads waiting on DevOps.
    let mut inbox = crate::messages::inbox(app, id).await?;
    let questions =
        crate::questions::Grant::new(app, login, a.project, a.conversation_id, id, "OPS");
    inbox += &crate::questions::read(app, id).await?;
    inbox += &crate::questions::reminder(&questions).await?;
    let label = if a.woken && !a.answered {
        crate::messages::LABEL
    } else if matches!(a.started_by.as_str(), "box" | "request") && !a.answered {
        "Current task (from the server, not the owner):"
    } else {
        "Current operator request:"
    };
    let mut skills = Vec::new();
    if server {
        skills.push("manage-fleet".to_owned());
    }
    if let Some(guide) = &docs {
        guide.record(&mut stats, &mut skills);
    }
    let docs = docs.map(|guide| guide.text).unwrap_or_default();
    sqlx::query(
        "UPDATE runs SET context_stats=$2,skills=$3,progress=CASE WHEN $4 THEN 'Reviewing the server' ELSE 'Reviewing the project''s machines' END
        WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
    )
    .bind(id)
    .bind(stats)
    .bind(skills)
    .bind(server)
    .fetch_one(&app.db)
    .await?;
    app.private_changed(login);
    // DevOps carries the request to its end: after each operation the host
    // hands its receipt back for the next step, until the model answers, a
    // step fails, the owner cancels or the step ceiling is reached. No clock
    // ends it.
    let mut ledger = operations::Ledger::from_saved(cut.as_ref().and_then(|c| c.receipt.clone()));
    let note = cut.map(|c| c.note()).unwrap_or_default();
    for step in 1..=MAX_STEPS {
        if step > 1 && !still_running(app, id).await? {
            break;
        }
        // A project's machine can change between two steps, also by this turn.
        sqlx::query(
            "UPDATE runs r SET machine_id=p.machine_id,environment_revision=p.environment_revision
             FROM projects p WHERE r.id=$1 AND p.id=$2",
        )
        .bind(id)
        .bind(a.project)
        .execute(&app.db)
        .await?;
        let context = match operations::snapshot(app, id, ledger.taken).await {
            Ok(context) => context,
            // A later step keeps the receipts already saved.
            Err(e) if ledger.taken => {
                ledger.stop(&e.to_string());
                break;
            }
            Err(e) => return Err(e),
        };
        let progress = if ledger.receipts().is_empty() {
            String::new()
        } else {
            format!(
                "Done so far for this request (host receipts, step {step} of at most {MAX_STEPS}). Take the next step, or answer when the goal is done or needs a person.\n{}\n",
                operations::recent(ledger.receipts())
            )
        };
        let prompt = format!(
            "Subfloor. Role OPS. {who} The host carries out the operations you choose.\n\n{fleet}\n{depth}{guide}{advice}{research}{question}\nEarlier exchanges in this DevOps chat\n{history}{docs}\n{inventory}\n{inbox}{progress}{note}{label}\n{request}",
            who = if server {
                "You are the server owner's DevOps agent."
            } else {
                "You are DevOps for one project, in a chat with one of its admins."
            },
            fleet = if server {
                format!(
                    "manage-fleet\n{}",
                    skills::body(include_str!("../skills/manage-fleet/SKILL.md"))
                )
            } else {
                PROJECT.to_owned()
            },
            depth = jobs::DEPTH,
            guide = jobs::communication(),
            advice = jobs::SETUP_ADVICE,
            research = research::GUIDANCE,
            question = crate::questions::GUIDANCE,
            inventory = context.prompt(),
            note = if step == 1 { note.as_str() } else { "" },
            request = a.prompt
        );
        if step > 1 {
            sqlx::query(
                "UPDATE runs SET progress='Choosing the next step'
                 WHERE id=$1 AND status='running' AND NOT cancel_requested",
            )
            .bind(id)
            .execute(&app.db)
            .await?;
            app.private_changed(login);
        }
        // Keep DevOps isolated from projects, native sessions, delegation and
        // steering. Codex, Claude Code and OpenCode can request a public guide
        // or research from the host.
        let lead_research = Some(research::tool::Grant::new(
            app,
            login,
            id,
            a.conversation_id,
            a.project,
        ));
        let opencode = if a.lead.provider == "opencode" {
            let model = a.lead.model.as_deref();
            Some(opencode::Launch::new(app, login, a.project, model, None).await?)
        } else {
            None
        };
        let job = Job {
            closing: false,
            bot_pr: false,
            kind: "ops".into(),
            prompt,
            profile: profile.clone(),
            provider: a.lead.provider.clone(),
            model: a.lead.model.clone(),
            effort: a.lead.effort.clone(),
            codex: app.cfg.codex.clone(),
            claude: app.cfg.claude.clone(),
            timeout: None,
            repo: Default::default(),
            worktree: Default::default(),
            session: None,
            mixed: None,
            inbox: None,
            background: None,
            opencode,
            remote: None,
            verify: None,
            named_checks: None,
            packs: Vec::new(),
            research: None,
            lead_research,
            records: None,
            machines: None,
            verifying: false,
            browser: None,
            questions: Some(questions.clone()),
            commands: Default::default(),
            scope: Vec::new(),
            full: None,
            pictures: Vec::new(),
            rules: None,
            author: None,
            test_files: None,
        };
        let result = match jobs::dispatch_operations(app, id, login, &job, &mut stop).await {
            Ok(result) => result,
            // Goes on later (src/jobs.rs).
            Err(e) if crate::resume::stopping() || e.is::<crate::runner::limits::Limited>() => {
                return Err(e);
            }
            // A later step's failure keeps the receipts already saved.
            Err(e) if ledger.taken => {
                ledger.stop(&format!("The model stopped before the next step: {e}"));
                break;
            }
            Err(e) => return Err(e),
        };
        if let Err(e) = models::record_more(app, id, &result.telemetry).await {
            eprintln!("Failed to record usage for {id}: {e}");
        }
        let next =
            operations::step(app, context, &result.answer, stop.clone(), &mut ledger).await?;
        if matches!(next, operations::Next::Stopped) && crate::resume::stopping() {
            anyhow::bail!("The server stopped during an operation.");
        }
        match next {
            operations::Next::Applied if step == MAX_STEPS => ledger.stop(&format!(
                "Stopped after {MAX_STEPS} operations, the most one request runs. Ask DevOps to carry on."
            )),
            operations::Next::Applied => {}
            operations::Next::Answered | operations::Next::Stopped => break,
        }
    }
    let receipt = ledger.receipt();
    // A woken DevOps turn that did not write on its thread answers it.
    if a.woken && !receipt.blocked && !crate::questions::asking(app, id).await {
        let written: Vec<Uuid> =
            sqlx::query_scalar("SELECT thread_id FROM role_messages WHERE from_run=$1")
                .bind(id)
                .fetch_all(&app.db)
                .await?;
        if let Ok(sender) = crate::messages::Sender::load(&app.db, id).await {
            crate::messages::reply_done(app, &sender, &receipt.answer, &written).await;
            crate::messages::wake_soon(app);
        }
    }
    finish(app, id, receipt).await
}

async fn still_running(app: &App, id: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT status='running' AND NOT cancel_requested FROM runs WHERE id=$1",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?)
}

async fn finish(app: &App, id: Uuid, receipt: operations::Receipt) -> Result<()> {
    let (status, progress) = if receipt.blocked {
        ("blocked", "Check the DevOps result before continuing.")
    } else {
        ("complete", "Answered")
    };
    sqlx::query(
        "UPDATE runs SET finished_at=now(),
        status=CASE WHEN cancel_requested THEN 'cancelled' ELSE $2 END,
        progress=CASE WHEN cancel_requested THEN 'Cancelled' ELSE $3 END,
        answer=CASE WHEN cancel_requested THEN answer ELSE $4 END,
        context_stats=CASE WHEN cancel_requested THEN context_stats
            ELSE context_stats||jsonb_build_object('receipt',$5::int) END
        WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .bind(status)
    .bind(progress)
    .bind(receipt.answer)
    .bind(receipt.receipts as i32)
    .execute(&app.db)
    .await?;
    Ok(())
}
