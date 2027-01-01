//! Keep the actual connections, grants and saved scripts on the host. A
//! handle is meaningful only in the particular inventory sent this turn.
use super::*;
use sqlx::FromRow;

#[derive(FromRow)]
struct Inventory {
    #[sqlx(flatten)]
    registration: Registered,
    observation: Option<Value>,
    pooled: bool,
    guest: Option<Value>,
    fresh: bool,
    work: Value,
    settings: Option<sqlx::types::Json<Settings>>,
    recheck_box: Option<Uuid>,
    recheck_revision: Option<i64>,
    review: Option<Value>,
}

#[derive(Clone, FromRow)]
pub(super) struct Registered {
    #[sqlx(flatten)]
    pub machine: Machine,
    runner: String,
    pub name: String,
    pub pause_revision: i64,
    pub paused: bool,
}

#[derive(Clone)]
pub(super) struct Choice {
    // Host-only binding, including the canonical machine behind an alias.
    pub guest: Option<Value>,
    pub pooled: bool,
    pub handle: String,
    pub trust: Option<Target>,
    pub registered: Option<Registered>,
    pub settings: Option<Settings>,
    /// The current rolling guest available for host recheck, including aliases.
    pub recheck_box: Option<(Uuid, i64)>,
    pub review: Option<Value>,
}

impl Choice {
    pub fn box_revision(&self, handles: &Handles) -> Option<(Uuid, i64)> {
        let id = self.registered.as_ref()?.machine.id;
        self.recheck_box
            .or_else(|| handles.boxes.iter().find(|b| b.0 == id).copied())
    }

    pub fn machine_revision(&self) -> Option<(i64, i64)> {
        self.registered
            .as_ref()
            .map(|m| (m.machine.revision, m.pause_revision))
    }

    pub async fn refreshed<'a>(&self, app: &App, inventory: &'a [Choice]) -> Api<&'a Choice> {
        let changed =
            || conflict("The selected machine or its test tag changed. Refresh the inventory.");
        let next = inventory
            .iter()
            .find(|c| c.handle == self.handle)
            .filter(|c| self.same_target(c))
            .ok_or_else(changed)?;
        if next.pooled {
            let peer = next
                .guest
                .as_ref()
                .and_then(|g| g["peer"].as_str())
                .ok_or_else(changed)?;
            let status = runner::boxes::status().await.map_err(problem)?;
            if !next
                .registration()?
                .machine
                .matches_peer(&app.cfg.state, &status, peer)
            {
                return Err(changed());
            }
        }
        Ok(next)
    }

    fn same_target(&self, next: &Self) -> bool {
        if self.trust != next.trust
            || self.guest != next.guest
            || self.pooled != next.pooled
            || self.settings.as_ref().map(|s| s.assignment_id)
                != next.settings.as_ref().map(|s| s.assignment_id)
        {
            return false;
        }
        match (&self.registered, &next.registered) {
            (Some(a), Some(b)) => {
                a.machine.id == b.machine.id
                    && a.runner == b.runner
                    && a.machine.kind == b.machine.kind
                    && a.machine.platform == b.machine.platform
                    && a.machine.address() == b.machine.address()
            }
            (None, None) => true,
            _ => false,
        }
    }

    pub fn registration(&self) -> Api<&Registered> {
        self.registered
            .as_ref()
            .ok_or_else(|| bad("Enroll this approved dev device first."))
    }
    pub fn kind(&self) -> &str {
        self.registered
            .as_ref()
            .map(|m| m.machine.kind.as_str())
            .unwrap_or_else(|| &self.trust.as_ref().unwrap().kind)
    }
    pub fn platform(&self) -> &str {
        self.registered
            .as_ref()
            .map(|m| m.machine.platform.as_str())
            .unwrap_or_else(|| &self.trust.as_ref().unwrap().platform)
    }
    pub fn label(&self) -> &str {
        if self.handle == "local" {
            "Local"
        } else if self.pooled
            && self.trust.is_none()
            && let Some(m) = &self.registered
        {
            &m.name
        } else {
            self.trust
                .as_ref()
                .and_then(|t| t.name.as_deref())
                .unwrap_or(&self.handle)
        }
    }

    /// What a person calls it: its registered name where the app shows one.
    pub fn shown(&self) -> &str {
        match (&self.trust, &self.registered) {
            (None, Some(m)) if self.handle != "local" => &m.name,
            _ => self.label(),
        }
    }

    fn describe(&self, active: Option<Uuid>, who: Who) -> Value {
        let mut data = json!({"target":self.handle,"label":self.label(),"kind":self.kind(),"platform":self.platform(),
            "registered":self.registered.is_some(),"trusted":self.trust.is_some()||self.handle=="local"});
        if self.pooled {
            // Inventory is a routing hint. A fresh identity check gates
            // every use, including preparation before the first loan.
            data["shared_test_box"] = json!(true);
            if self.platform() == "windows" {
                data["guidance"] = json!(manage::WINDOWS_TOOLS);
            }
        }
        if matches!(who, Who::Server | Who::Adm { owner: true }) {
            data["automatic_pairing"] = json!(
                self.trust
                    .as_ref()
                    .map_or_else(|| self.pooled && self.platform() == "linux", |t| t.install)
            );
        }
        if let Some(m) = &self.registered {
            // DevOps matches the person's words to a tailnet machine by the
            // name the app shows. A trusted SSH machine keeps its
            // label instead: its registered name may be a connection alias.
            if matches!(who, Who::Server | Who::Project)
                && self.trust.is_none()
                && self.handle != "local"
            {
                data["name"] = json!(m.name.chars().take(64).collect::<String>());
            }
            data["paused"] = json!(m.paused);
            if active.is_some() {
                data["active"] = json!(Some(m.machine.id) == active);
                data["assigned"] = json!(self.settings.is_some());
            }
        }
        if let Some(s) = &self.settings {
            data["packs"] = json!(s.packs);
            data["verification_saved"] = json!(!s.verify.trim().is_empty());
            data["live_drive_saved"] = json!(!s.live_drive.trim().is_empty());
            data["named_checks"] =
                json!(runner::checks::labels(&s.verify, &s.named_checks).unwrap_or_default());
            if !s.revit_year.is_empty() {
                data["revit_year"] = json!(s.revit_year);
            }
        }
        if self.recheck_box.is_some() {
            data["test_box_recheck"] = json!(true);
            if self.platform() != "windows" {
                data["box_command"] = json!(true);
            }
        }
        data
    }
}

/// The add-ons as a model needs them. A receipt says what a missing one needs.
fn packs() -> Vec<Value> {
    dev::catalog()
        .iter()
        .map(|p| {
            let mut pack = json!({"id":p.id,"platforms":p.platforms,"gives":p.summary});
            if let Some(other) = p.requires {
                pack["requires"] = json!(other);
            }
            pack
        })
        .collect()
}

#[derive(Clone, FromRow)]
pub(super) struct Request {
    pub project: Uuid,
    pub revision: i64,
    pub kind: String,
    pub platform: String,
    pub packs: Vec<String>,
    pub name: String,
}

pub(super) struct Project {
    pub id: Uuid,
    pub grant: Uuid,
    pub path: String,
    pub active: Uuid,
    pub environment_revision: i64,
    /// Merging deploys to a server. None: nobody said yet.
    pub deploys: Option<bool>,
    pub request_revision: i64,
    pub head: Option<baseline::Head>,
}

pub(crate) struct Context {
    pub(super) run: Uuid,
    pub(super) login: String,
    pub(super) project: Option<Project>,
    pub(super) inventory: Vec<Choice>,
    pub(super) requests: Vec<(String, Request)>,
    pub(super) handles: super::server::Handles,
    /// The owner sent this request from the server itself.
    pub(super) loopback: bool,
    pub(super) who: Who,
    pub(super) asked: bool,
    pub(super) setup_from_role: bool,
    /// The inventory as the agent reads it.
    pub(super) data: Value,
}
impl Context {
    /// The inventory a turn starts with. DevOps has its instructions with it;
    /// ADM reads those once, in its session's fixed part (`reference`).
    pub(crate) fn prompt(&self) -> String {
        let (to, example) = match self.who {
            Who::Project => ("this project's ADM", "ADM"),
            _ => ("the ADM of a project, by its handle", "PROJECT"),
        };
        let how = match self.who {
            Who::Adm { .. } => String::new(),
            who => format!(
                "{}\n{}",
                command::instructions(who),
                crate::messages::writing(to, example)
            ),
        };
        format!("{how}Current inventory\n{}", self.data)
    }
}

/// What a project admin's ADM reads of its operations.
pub(crate) fn reference(owner: bool) -> &'static str {
    command::instructions(Who::Adm { owner })
}

/// A fresh view for one step. `taken` is whether an earlier step of this
/// request already saved an effect.
pub(crate) async fn snapshot(app: &App, run: Uuid, taken: bool) -> anyhow::Result<Context> {
    load(app, run, taken)
        .await
        .map_err(|e| anyhow::Error::msg(e.1))
}

pub(super) async fn load(app: &App, run: Uuid, taken: bool) -> Api<Context> {
    let mut tx = app.db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let (login,pid,grant,role,asked,setup_from_role)=sqlx::query_as::<_,(String,Option<Uuid>,Option<Uuid>,String,bool,bool)>(
        "SELECT c.owner_login,c.project_id,r.setup_grant,c.role,persons_word(r.id),
            c.role='ADM' AND EXISTS(SELECT FROM role_messages m
                WHERE m.id=r.role_message AND m.woke_run=r.id
                  AND (m.from_project=c.project_id OR (m.from_role='OPS' AND m.from_project IS NULL)))
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 AND r.kind='ask' AND r.status='running' AND NOT r.cancel_requested
           AND r.setup_taken=$3 AND NOT r.interrupted AND r.job_parent IS NULL AND NOT r.job_follow_up
           AND ((c.role IN ('ADM','OPS') AND c.project_id IS NOT NULL AND r.setup_grant IS NOT NULL)
             OR (c.role='OPS' AND c.project_id IS NULL AND r.setup_grant IS NULL AND c.owner_login=$2))"
    ).bind(run).bind(LOCAL).bind(taken).fetch_optional(&mut *tx).await?.ok_or_else(denied)?;
    let owner = login == LOCAL;
    let who = match (role.as_str(), pid) {
        ("OPS", Some(_)) => Who::Project,
        ("OPS", None) => Who::Server,
        _ => Who::Adm { owner },
    };
    let mut project = None;
    let mut request = requests::Summary::default();
    if let (Some(id), Some(grant)) = (pid, grant) {
        let (path, active, environment_revision, deploys) =
            sqlx::query_as::<_, (String, Uuid, i64, Option<bool>)>(
                "SELECT p.path,p.machine_id,p.environment_revision,p.merge_deploys
             FROM projects p JOIN members m ON m.project_id=p.id
             JOIN runs r ON r.id=$4 AND p.machine_id=r.machine_id
             WHERE p.id=$1 AND m.login=$2 AND m.grant_id=$3 AND m.role='admin'",
            )
            .bind(id)
            .bind(&login)
            .bind(grant)
            .bind(run)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(stale)?;
        request = requests::summary(&mut tx, id, &login).await?;
        project = Some(Project {
            id,
            grant,
            path,
            active,
            environment_revision,
            deploys,
            request_revision: request.revision,
            head: None,
        });
    }
    let requests=sqlx::query_as::<_,Request>(
        "SELECT q.project_id AS project,q.revision,q.kind,q.platform,q.packs,left(p.name,100) AS name
         FROM machine_requests q JOIN projects p ON p.id=q.project_id
         WHERE q.status='pending' AND ($1::uuid IS NULL OR p.id=$1)
         ORDER BY q.requested_at,q.project_id LIMIT 24"
    ).bind(pid).fetch_all(&mut *tx).await?;
    let mut pending = Vec::new();
    let mut request_data = Vec::new();
    // One request per project: another one of it is another item.
    let ids: Vec<_> = requests
        .iter()
        .map(|q| format!("{} {}", q.project, q.revision))
        .collect();
    let keys = super::server::handles('r', &ids);
    for (q, key) in requests.into_iter().zip(keys) {
        request_data.push(json!({"request":key,"project":q.name,"kind":q.kind,"platform":q.platform,"packs":q.packs}));
        pending.push((key, q));
    }
    let active = project.as_ref().map(|p| p.active);
    let machines=sqlx::query_as::<_,Inventory>(
        "SELECT d.*,s.paused,s.pause_revision,coalesce(i.fresh,false) AS fresh,to_jsonb(e) AS settings,
         EXISTS(SELECT FROM pooled_machines WHERE id=d.id) AS pooled,
         CASE WHEN $2 THEN dev_work_counts(d.id) ELSE '{}'::jsonb END AS work,
         CASE WHEN g.live THEN jsonb_build_object('id',g.machine_id,'peer',g.peer_id,'account',g.account,'platform',g.platform,'reset',g.reset) END AS guest,
         x.machine_id AS recheck_box,x.revision AS recheck_revision,
         CASE WHEN $2 AND $1 IS NULL THEN g.look END AS review
         FROM dev_machines d JOIN machine_maintenance s ON s.machine_id=d.id
         JOIN setup_inventory i ON i.id=d.id LEFT JOIN dev_environments e ON e.machine_id=d.id AND e.project_id=$1
         LEFT JOIN box_aliases a ON a.machine_id=d.id
         LEFT JOIN test_boxes g ON g.machine_id=coalesce(a.box_id,d.id)
         LEFT JOIN test_boxes x ON $5 AND x.machine_id=g.machine_id AND x.live AND x.reset='rolling'
         WHERE $2 OR e.machine_id IS NOT NULL OR x.machine_id=d.id
         ORDER BY (d.id=$3) DESC,(d.id=$4) DESC,x.machine_id IS NULL,e.machine_id IS NULL,d.kind<>'local',d.id
         LIMIT CASE WHEN $5 THEN NULL ELSE 48 END"
    ).bind(pid).bind(owner).bind(active).bind(request.offered).bind(matches!(who, Who::Adm { .. })).fetch_all(&mut *tx).await?;
    // The owner can assess a shared change before acting. Include accepted
    // work even after a project switches away, and prioritize busy targets
    // within the bounded sample. No job labels, prompts, paths or logins.
    let affected = if owner && pid.is_none() {
        sqlx::query_as::<_, (Uuid, Value)>(
            "WITH work AS (
                SELECT machine_id,project_id,status FROM machine_work
                UNION ALL
                SELECT $1,project_id,'background' FROM background_jobs WHERE state IN ('queued','running')
             ), usage AS (
                SELECT machine_id,project_id,array_agg(DISTINCT status ORDER BY status) AS states
                FROM work GROUP BY machine_id,project_id
             )
             SELECT a.machine_id,jsonb_build_object('name',left(p.name,64),'active',p.machine_id=a.machine_id,
                    'work',coalesce(u.states,'{}'))
             FROM (SELECT machine_id,project_id FROM dev_environments
                   UNION SELECT machine_id,project_id FROM usage) a
             LEFT JOIN usage u USING(machine_id,project_id)
             JOIN projects p ON p.id=a.project_id
             ORDER BY u.states IS NULL,(p.machine_id=a.machine_id) DESC,p.name,p.id,a.machine_id LIMIT 48",
        )
        .bind(HERE)
        .fetch_all(&mut *tx)
        .await?
    } else {
        vec![]
    };
    let trusted = dev::trusted_targets(&app.cfg.state);
    let config_problem = trusted.is_err();
    let mut trusted = trusted.unwrap_or_default();
    let mut inventory = Vec::new();
    let mut targets = Vec::new();
    let ids: Vec<_> = machines
        .iter()
        .map(|m| m.registration.machine.id.to_string())
        .collect();
    let keys = super::server::handles('m', &ids);
    for (row, key) in machines.into_iter().zip(keys) {
        let machine = &row.registration.machine;
        let offered = request.offered == Some(machine.id);
        let trust = trusted
            .iter()
            .position(|t| t.matches(machine))
            .map(|k| trusted.remove(k));
        // The owner can choose to save dev checks on a shared guest.
        // Other admins see unassigned rolling guests for repairs only.
        if pid.is_some()
            && row.pooled
            && row.settings.is_none()
            && row.recheck_box.is_none()
            && !matches!(who, Who::Adm { owner: true })
        {
            continue;
        }
        let handle = if machine.id == HERE {
            "local".into()
        } else if let Some(t) = &trust {
            t.choice.clone()
        } else {
            key
        };
        let settings = row.settings.map(|e| e.0);
        let choice = Choice {
            pooled: row.pooled,
            guest: row.guest,
            handle,
            trust,
            registered: Some(row.registration),
            settings,
            recheck_box: row.recheck_box.zip(row.recheck_revision),
            review: row.review,
        };
        let mut data = choice.describe(active, who);
        if offered {
            data["offered"] = json!(true);
        }
        if owner {
            data["work"] = row.work;
            if pid.is_none() {
                let id = choice.registration()?.machine.id;
                let projects: Vec<_> = affected
                    .iter()
                    .filter(|(machine, _)| *machine == id)
                    .map(|(_, project)| project)
                    .collect();
                data["work"]["projects"] = json!(projects);
            }
        }
        if let Some(probe) = row.observation {
            data["last_check"] = json!({"fresh":row.fresh,"available":probe["available"],"runner":probe["runner"],"tools":probe["tools"],
                "live_drive":probe["live_drive"],"revit_years":probe["revit_years"]});
        }
        inventory.push(choice);
        targets.push(data);
    }
    // The server picture: what the owner sees across projects, never
    // another person's chat, a secret value or a connection detail.
    let server = owner && pid.is_none();
    let loopback = server
        && sqlx::query_scalar::<_, bool>("SELECT loopback FROM ops_requests WHERE run_id=$1")
            .bind(run)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or(false);
    let mut handles = super::server::Handles::default();
    let mut picture = Value::Null;
    let mut addresses = Vec::new();
    if server {
        let (list, projects) = super::server::projects(&mut tx).await?;
        let (work, work_handles) = super::server::work(&mut tx, run, &projects).await?;
        let machines: Vec<_> = inventory
            .iter()
            .filter_map(|c| {
                c.registered
                    .as_ref()
                    .map(|m| (m.machine.id, c.handle.clone()))
            })
            .collect();
        addresses = inventory
            .iter()
            .filter_map(|c| {
                c.registered
                    .as_ref()
                    .map(|m| m.machine.address().to_owned())
            })
            .collect();
        let (boxes, revisions) = super::server::boxes(&mut tx, &machines, &projects).await?;
        picture = list;
        picture["work"] = work;
        picture["queue"] = json!(
            "Several turns run at once, within the server's caps and each project's seats; a queued turn's reason says what it waits for. This DevOps request is running now."
        );
        picture["test_boxes"] = boxes;
        let asked = super::super::trust::pending(&mut tx).await?;
        if !asked.is_empty() {
            picture["waiting_for_approval"] = json!(asked);
        }
        handles.projects = projects;
        handles.work = work_handles;
        handles.boxes = revisions;
    }
    tx.commit().await?;
    if server {
        super::server::outside(app, &mut picture, &mut handles, &addresses).await;
    }
    if owner {
        for target in trusted.into_iter().take(24) {
            let choice = Choice {
                pooled: false,
                guest: None,
                handle: target.choice.clone(),
                trust: Some(target),
                registered: None,
                settings: None,
                recheck_box: None,
                review: None,
            };
            targets.push(choice.describe(active, who));
            inventory.push(choice);
        }
    }
    if let Some(p) = &mut project {
        p.head = baseline::head(&p.path).await.ok();
    }
    let mut data = json!({"role":role,"server_owner":owner,
        "targets":targets,"pending":request_data,"packs":packs()});
    if let Some(p) = &project {
        data["committed_head"] = json!(p.head.as_ref().map(|h| &h.commit));
        data["merging_deploys"] = json!(p.deploys);
        data["request_status"] = request.data["status"].clone();
        data["machine_request"] = request.data;
    }
    if let (Who::Project, Some(id)) = (who, pid) {
        // Report faults by name, without handing out machine controls.
        let pool = super::super::boxes::pool(app, id).await?;
        data["test_boxes"] = Value::Array(
            pool.iter()
                .map(|m| {
                    let b = &m["box"];
                    json!({"machine":m["name"],"platform":m["platform"],"state":b["state"],
                        "mode":b["mode"],"capabilities":b["capabilities"],"waiting":b["waiting"],"look":b["look"],
                        "cleanup_status":b["cleanup_status"]})
                })
                .collect(),
        );
    }
    if !picture.is_null() {
        data["server"] = picture;
    }
    if owner && config_problem {
        data["trust_problem"] = json!(
            "The entries in the owner's own dev_ssh_config cannot be read. Its file must stay private (0600)."
        );
    }
    if data.to_string().len() > 96 * 1024 {
        return Err(conflict(
            "The machine inventory is too large for this setup turn.",
        ));
    }
    Ok(Context {
        run,
        login,
        project,
        inventory,
        requests: pending,
        handles,
        loopback,
        who,
        asked,
        setup_from_role,
        data,
    })
}
