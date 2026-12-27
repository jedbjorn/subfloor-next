pub(crate) mod board;
pub(crate) mod defaults;
pub(crate) mod merge;
pub(crate) mod repository;
mod sprint;

use crate::{
    Api, ApiError, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
};
use axum::{
    Json,
    extract::{Extension, Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{Acquire, Postgres, Transaction};
use uuid::Uuid;

use crate::team::is_team as team;
type Actor = Extension<Operator>;
pub(crate) fn ok() -> Api {
    Ok(Json(json!({"ok":true})))
}
pub(crate) fn text(s: &str, limit: usize) -> Result<&str, ApiError> {
    let s = s.trim();
    if s.len() > limit {
        Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!(
                "This text is {} bytes; the most is {limit}. Shorten it, or split it into parts.",
                s.len()
            ),
        ))
    } else if s.is_empty() || s.contains('\0') {
        Err(bad("Value is empty or invalid."))
    } else {
        Ok(s)
    }
}
pub(crate) async fn access(app: &App, id: Uuid, login: &str, admin: bool) -> Api<()> {
    let role = sqlx::query_scalar::<_, String>(
        "SELECT role FROM members WHERE project_id=$1 AND login=$2",
    )
    .bind(id)
    .bind(login)
    .fetch_one(&app.db)
    .await?;
    if admin && role != "admin" {
        return Err(denied());
    }
    Ok(())
}

pub async fn status(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    let result=sqlx::query_scalar::<_,Value>("
        WITH commands AS (
            SELECT count(*) FILTER(WHERE j.state IN ('queued','running')) AS working,
                   count(*) FILTER(WHERE j.state IN ('failed','timed_out','lost')
                        AND coalesce(r.job_wake,'off') IN ('off','skipped')) AS attention
            FROM background_jobs j JOIN members m ON m.project_id=j.project_id AND m.login=j.owner_login
            LEFT JOIN runs r ON r.id=j.source_run
            WHERE j.owner_login=$1 AND (j.finished_at IS NULL OR j.finished_at>now()-interval '24 hours')),
        private_status AS (
            SELECT i.status FROM check_in i WHERE i.owner_login=$1
            UNION ALL SELECT 'blocked' FROM pending_questions WHERE owner_login=$1
            UNION ALL SELECT 'blocked' FROM waiting_questions WHERE owner_login=$1)
        SELECT jsonb_build_object(
            'running',count(*) FILTER(WHERE status IN ('queued','running'))+(SELECT working FROM commands)
                +(SELECT count(*) FROM acceptance_checks a JOIN members m ON m.project_id=a.project_id
                    AND m.login=a.login WHERE a.login=$1 AND a.status IN ('queued','running')),
            'action_needed',count(*) FILTER(WHERE status IN ('failed','blocked'))+(SELECT attention FROM commands))
        FROM private_status")
        .bind(login).fetch_one(&app.db).await?;
    Ok(Json(result))
}

// Personal project badges use Check in's latest-turn and dismissal rules.
// The drawer and its notification dot request these summaries, throttled and
// independently of state polling.
pub async fn project_badges(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    let result = sqlx::query_scalar::<_, Value>(
        "WITH signals AS (
            SELECT project_id,CASE WHEN question IS NOT NULL OR status IN ('failed','blocked')
                THEN 3 ELSE 2 END AS priority
            FROM check_in WHERE owner_login=$1 AND project_id IS NOT NULL
            UNION ALL
            SELECT project_id,3 FROM pending_questions WHERE owner_login=$1
            UNION ALL
            SELECT project_id,3 FROM waiting_questions WHERE owner_login=$1 AND project_id IS NOT NULL
            UNION ALL
            SELECT j.project_id,CASE WHEN j.state IN ('queued','running') THEN 2
                WHEN j.state='succeeded' THEN 1 ELSE 3 END
            FROM background_jobs j JOIN members m ON m.project_id=j.project_id AND m.login=j.owner_login
            LEFT JOIN runs r ON r.id=j.source_run
            WHERE j.owner_login=$1 AND (
                j.state IN ('queued','running')
                OR (j.finished_at>now()-interval '24 hours' AND
                    (j.state='succeeded' OR (j.state IN ('failed','timed_out','lost')
                        AND coalesce(r.job_wake,'off') IN ('off','skipped')))))
            UNION ALL
            SELECT a.project_id,CASE WHEN a.status IN ('queued','running') THEN 2
                WHEN a.status='passed' THEN 1 ELSE 3 END
            FROM acceptance_checks a
            JOIN members m ON m.project_id=a.project_id AND m.login=a.login
            JOIN runs r ON r.id=a.run_id
            JOIN conversations c ON c.id=r.conversation_id AND c.project_id=a.project_id
                AND c.owner_login=a.login
            WHERE a.login=$1 AND (
                a.status IN ('queued','running')
                OR (a.status IN ('failed','blocked','passed') AND NOT a.cancel_requested
                    AND a.finished_at>now()-interval '24 hours'))
            AND NOT EXISTS (SELECT FROM acceptance_checks newer WHERE newer.run_id=a.run_id
                AND newer.login=a.login AND (newer.created_at,newer.id)>(a.created_at,a.id))
            UNION ALL
            SELECT c.project_id,1 FROM conversations c
            JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
            JOIN LATERAL (
                SELECT status,finished_at FROM runs WHERE conversation_id=c.id
                ORDER BY created_at DESC,id DESC LIMIT 1
            ) r ON r.status IN ('complete','verified') AND r.finished_at>now()-interval '24 hours'
            WHERE c.owner_login=$1
        ), priorities AS (
            SELECT project_id,max(priority) AS priority FROM signals GROUP BY project_id
        )
        SELECT coalesce(jsonb_object_agg(m.project_id,CASE s.priority
            WHEN 3 THEN 'attention' WHEN 2 THEN 'running' WHEN 1 THEN 'finished' ELSE 'idle' END),'{}')
        FROM members m LEFT JOIN priorities s ON s.project_id=m.project_id WHERE m.login=$1",
    )
    .bind(login)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(result))
}

#[derive(Deserialize)]
pub struct Selection {
    project: Option<Uuid>,
    conversation: Option<Uuid>,
    review: Option<Uuid>,
    output: Option<Uuid>,
}

fn unavailable_link() -> ApiError {
    ApiError(
        StatusCode::NOT_FOUND,
        "This chat, review or output is unavailable. Check the link and your project access."
            .into(),
    )
}

pub async fn state(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Extension(crate::auth::LocalConnection(local)): Extension<crate::auth::LocalConnection>,
    Query(sel): Query<Selection>,
) -> Api {
    let db = &app.db;
    let rows = sqlx::query_as::<_, (Uuid, Value)>(&format!(
        "SELECT p.id,to_jsonb(p)||jsonb_build_object('role',m.role,'dev_paused',s.paused,
          'github',{},
          'check_labels',jsonb_path_query_array(e.named_checks,'$[*].label'),
          'active_jobs',(SELECT count(*) FROM background_jobs j WHERE j.project_id=p.id
              AND j.owner_login=m.login AND j.state IN ('queued','running')),
          'shared',EXISTS(SELECT FROM members a WHERE a.project_id=p.id AND a.login<>'local'),
          'seats',team_seats(p.id))
        FROM projects p JOIN members m ON m.project_id=p.id
        JOIN machine_maintenance s ON s.machine_id=p.machine_id
        JOIN project_environments e ON e.project_id=p.id AND e.machine_id=p.machine_id
        WHERE m.login=$1 ORDER BY p.created_at",
        crate::github::found::ROW
    ))
    .bind(&login)
    .fetch_all(db)
    .await?;
    // Explicit links must resolve to their own chat, even if it is outside
    // the recent list. Missing and unauthorized IDs look the same.
    let (pid, selected, target) =
        if sel.conversation.is_some() || sel.review.is_some() || sel.output.is_some() {
            if sel.review.is_some() && sel.output.is_some() {
                return Err(bad("Open one review or output at a time."));
            }
            let (pid, cid, target) = sqlx::query_as::<_, (Uuid, Uuid, Option<Uuid>)>(
                "WITH linked AS (
                SELECT id,conversation_id FROM runs
                WHERE id=coalesce($3::uuid,(SELECT run_id FROM outputs WHERE id=$4))
                AND ($3 IS NULL OR kind<>'ask'))
             SELECT c.project_id,c.id,l.id FROM conversations c
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             LEFT JOIN linked l ON l.conversation_id=c.id
             WHERE c.owner_login=$1 AND c.id=coalesce($2::uuid,(SELECT conversation_id FROM linked))
             AND ($5::uuid IS NULL OR c.project_id=$5)
             AND (($3 IS NULL AND $4 IS NULL) OR l.id IS NOT NULL)",
            )
            .bind(&login)
            .bind(sel.conversation)
            .bind(sel.review)
            .bind(sel.output)
            .bind(sel.project)
            .fetch_optional(db)
            .await?
            .ok_or_else(unavailable_link)?;
            (Some(pid), Some(cid), target)
        } else {
            let pid = sel
                .project
                .filter(|id| rows.iter().any(|r| r.0 == *id))
                .or_else(|| rows.first().map(|r| r.0));
            (pid, None, None)
        };
    let invitations = crate::sharing::inbox(&app, &login).await?;
    let shared = rows
        .iter()
        .any(|r| Some(r.0) == pid && r.1["shared"] == true);
    let projects: Vec<_> = rows
        .into_iter()
        .map(|(id, mut row)| {
            crate::github::found::explain(id, &mut row["github"], Some(id) == pid);
            row
        })
        .collect();
    let release = match pid {
        Some(id) => crate::releases::current(&app, id, &login).await?,
        None => None,
    };
    let delivery_defaults = match pid {
        Some(id) => Some(defaults::current(db, id, &login).await?),
        None => None,
    };
    let global_delivery = defaults::global(db, &login).await?;
    let global_presets = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(g)-'login'||'{\"source\":\"global\"}'::jsonb FROM global_presets g
         WHERE login=$1 ORDER BY role,workload",
    )
    .bind(&login)
    .fetch_all(db)
    .await?;
    let prefs = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('profile',profile,'style',style,'theme',theme,
           'converter_profile',converter_profile,'converter_style',converter_style)
         FROM operators WHERE login=$1",
    )
    .bind(&login)
    .fetch_one(db)
    .await?;
    // What each role and workload runs on here. A global one says so.
    let presets = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(p)-'login'-'project_id'-'follow_latest'-'source'
             || CASE WHEN follow_latest THEN '{\"follow_latest\":true}'::jsonb ELSE '{}'::jsonb END
             || CASE source WHEN 'global' THEN '{\"source\":\"global\"}'::jsonb ELSE '{}'::jsonb END
         FROM effective_presets p WHERE project_id=$1 AND login=$2 ORDER BY role, workload",
    )
    .bind(pid)
    .bind(&login)
    .fetch_all(db)
    .await?;
    let (cid, threads, agent_work) = chat_index(&app, &login, pid, selected, None).await?;
    let agent_history = crate::team::histories(db, pid, &login).await?;
    let decisions = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(d)-'later_changed'||jsonb_build_object('number',n.number,'title',decision_title(d.body),
             'author',credit(d.author,NULL,(SELECT sole_member($1)),$3),
             'accepted_by',credit(nullif(d.accepted_by,d.author),NULL,(SELECT sole_member($1)),$3),
             'imported',EXISTS(SELECT FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id
                 WHERE l.kind='decision' AND l.id=d.id AND i.undone_at IS NULL),
             'replaces',coalesce(CASE WHEN d.supersedes IS NOT NULL THEN decision_replaces_refs(d.id) END,'[]'),
             -- Most have no links: up to 500 of these are read on every change.
             'features',coalesce(CASE WHEN d.supersedes IS NOT NULL OR EXISTS(SELECT FROM feature_decisions WHERE decision_id=d.id)
                 OR EXISTS(SELECT FROM decision_links WHERE decision_id=d.id) THEN decision_feature_refs(d.id) END,'[]'))
             ||jsonb_strip_nulls(jsonb_build_object('submission',
                 decision_submission_item(d.id,$2)-ARRAY['body','replaces','features','later']))
         FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id
         JOIN members m ON m.project_id=d.project_id AND m.login=$2
         WHERE d.project_id=$1 AND d.status IN ('active','proposed')
         ORDER BY d.created_at DESC,n.number LIMIT 500",
    )
    .bind(pid)
    .bind(&login)
    .bind(crate::teammates::owner(&app))
    .fetch_all(db)
    .await?;
    let team_work = match pid {
        Some(id) if shared => crate::teammates::work(&app, id, &login).await?,
        _ => Vec::new(),
    };
    let runs = turns(db, cid, pid, &login, None, None, None).await?;
    // Keep an isolated historical turn out of the contiguous paging window.
    let linked_run = if let Some(id) = target
        && !runs.iter().any(|r| r["id"] == id.to_string())
    {
        Some(
            turns(db, cid, pid, &login, None, None, Some(id))
                .await?
                .pop()
                .ok_or_else(unavailable_link)?,
        )
    } else {
        None
    };
    let sprints = turns(db, cid, pid, &login, Some("sprint"), None, None).await?;
    let minis = turns(db, cid, pid, &login, Some("build"), None, None).await?;
    let (now, questions, mark, retained) = sqlx::query_as::<_, (i64, i64, String, Vec<Uuid>)>(
        "SELECT run_ms(clock_timestamp()),count(*)+(SELECT count(*) FROM pending_questions WHERE owner_login=$1)
             +(SELECT count(*) FROM waiting_questions WHERE owner_login=$1)
             +(SELECT count(*) FROM waiting_decisions WHERE login=$1)
             +(SELECT count(*) FROM waiting_cards WHERE login=$1)
             +(SELECT count(*) FROM waiting_launches WHERE login=$1),
             -- Changes with any of their questions, so a client reads those only then.
             concat((SELECT max(changed_at) FROM questions WHERE owner_login=$1),' ',
                 (SELECT count(*) FROM question_answers WHERE owner_login=$1 AND delivered_at IS NULL)),
             -- Invalidate previews in older pages already loaded by this reader.
             ARRAY(SELECT f.id FROM chat_files f JOIN members m ON m.project_id=f.project_id AND m.login=f.owner_login
                   WHERE f.conversation_id=$2 AND f.owner_login=$1 AND f.deleted_at IS NULL)
         FROM check_in WHERE owner_login=$1 AND question IS NOT NULL",
    )
    .bind(&login)
    .bind(cid)
    .fetch_one(db)
    .await?;
    // Finished work that waits for their merge is a question too, as in Check in.
    let merges = crate::github::merge::waiting_on(&app.db, &login).await?;
    let questions = questions + merges.as_array().map_or(0, |list| list.len() as i64);
    let opencode = crate::connections::opencode(&app, &login).await;
    let update_result = if login == LOCAL {
        crate::server_update::result(&app).await?
    } else {
        None
    };
    Ok(Json(
        json!({"build":crate::server_update::running(),"update_result":update_result,"projects":projects,"invitations":invitations,"project_id":pid,"conversations":threads,"conversation_id":cid,"agent_history":agent_history,"agent_work":agent_work,
        "decisions":decisions,"team_work":team_work,"release":release,"user":if login==LOCAL{app.access().owner}else{login.clone()},"is_owner":login==LOCAL,"reserve":crate::limits::Limits::read(&app.db).await?.reserve,"can_maintain":login==LOCAL && local,
        "model":app.cfg.model.as_deref().unwrap_or("Codex default"),"effort":app.cfg.effort.as_deref().unwrap_or("default"),
        "commands_default":crate::commands::server_default(db).await?,
        "server_defaults":crate::server_defaults::shown(db).await?,
        "preferences":prefs,"presets":presets,"delivery_defaults":delivery_defaults,"opencode":opencode,
        "global_presets":global_presets,"global_delivery":global_delivery,
        "role_defaults":crate::models::defaults::shown(&app, &login),
        "runs":runs,"retained_files":retained,"linked_run":linked_run,"sprints":sprints,
        "mini_sprints":minis,"server_ms":now,"questions":questions,"questions_mark":mark}),
    ))
}

#[derive(Deserialize)]
pub(crate) struct HistoryPage {
    role: String,
    lane: Option<i32>,
    before: Option<Uuid>,
}

/// A separate, indexed cursor only when a history is longer than the
/// project-wide recent window. It never loads a transcript or takes Current.
pub(crate) async fn history_page(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Query(page): Query<HistoryPage>,
) -> Api {
    access(&app, id, &login, false).await?;
    Ok(Json(json!(
        chat_index(&app, &login, Some(id), None, Some(page))
            .await?
            .1
    )))
}

async fn chat_index(
    app: &App,
    login: &str,
    pid: Option<Uuid>,
    selected: Option<Uuid>,
    page: Option<HistoryPage>,
) -> Api<(Option<Uuid>, Vec<Value>, Value)> {
    // Reserve a slot for the selected chat without sorting every thread.
    // Rare off-page histories use the exact same scoped previews and links.
    let with = if page.is_some() {
        "WITH threads AS (
            SELECT * FROM conversations WHERE owner_login=$1 AND project_id=$2 AND role<>'OPS'
              AND role=$3 AND coalesce(lane,0)=coalesce($4,0) AND agent_history_chat(conversations)
              AND ($5::uuid IS NULL OR (updated_at,id)<(
                SELECT updated_at,id FROM conversations WHERE owner_login=$1 AND project_id=$2
                  AND role=$3 AND coalesce(lane,0)=coalesce($4,0) AND id=$5))
            ORDER BY updated_at DESC,id DESC LIMIT 200)"
    } else {
        "WITH threads AS (
        (SELECT * FROM conversations WHERE owner_login=$1 AND project_id=$2 AND role<>'OPS' AND id IS DISTINCT FROM $3
         AND agent_history_chat(conversations) ORDER BY updated_at DESC LIMIT (CASE WHEN $3::uuid IS NULL THEN 500 ELSE 499 END))
        UNION ALL
        SELECT * FROM conversations WHERE owner_login=$1 AND project_id=$2 AND role<>'OPS' AND id=$3)"
    };
    let sql = with.to_owned()+"
        SELECT c.id,(to_jsonb(c)-'owner_login'-'auto_close')||CASE WHEN h.conversation_id IS NOT NULL THEN jsonb_build_object('current',true) ELSE '{}'::jsonb END||jsonb_strip_nulls(to_jsonb(last_turn))||jsonb_strip_nulls(to_jsonb(added)) FROM threads c
        JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
        LEFT JOIN current_chats h ON h.conversation_id=c.id AND h.project_id=c.project_id
            AND h.login=c.owner_login AND h.role=c.role AND h.lane=c.lane
        JOIN LATERAL (SELECT status,kind,w.work_ref,w.feature_ref,setup,people.subagents,CASE WHEN status='running' THEN id END AS running_id,paused,
            CASE WHEN NOT question_set_aside THEN question END AS question,
            CASE WHEN input_open THEN (SELECT q.id FROM pending_questions q WHERE q.run_id=r.id) END AS live_question_id,
            (SELECT nullif(count(*),0) FROM questions q WHERE q.conversation_id=c.id AND q.status='open') AS open_questions,
            CASE WHEN input_open AND live_message<>'' THEN left(live_message,240)
                 WHEN status IN ('queued','running','blocked','failed','cancelled') THEN left(work_progress(kind,status,progress,c.project_id),240)
                 WHEN length(answer)>480 THEN left(answer,240)||E'\n…\n'||right(answer,240)
                 ELSE answer END AS preview
            FROM (SELECT id,job_parent,status,kind,(setup_grant IS NOT NULL AND (setup_taken OR coalesce((context_stats->>'receipt')::int,0)>0)) AS setup,
                         question_set_aside,question,input_open,live_message,progress,answer,
                         CASE WHEN status='blocked' AND delivery IS NULL AND resume_at IS NOT NULL THEN true END AS paused
                  FROM runs WHERE conversation_id=c.id ORDER BY created_at DESC,id DESC LIMIT 1) r
            LEFT JOIN LATERAL (
                SELECT * FROM work_references WHERE run_id=coalesce(r.job_parent,r.id) LIMIT 1
            ) w ON w.conversation_id=c.id AND w.project_id=c.project_id AND w.owner_login=c.owner_login
            LEFT JOIN (
                SELECT coalesce(source.conversation_id,e.conversation_id) AS chat,sum(a.running) AS subagents
                FROM subagent_activity a JOIN runs e ON e.id=a.work_id
                JOIN conversations own ON own.id=e.conversation_id
                LEFT JOIN launch_proposals p ON p.launched_run=e.id AND e.temporary_mini
                LEFT JOIN runs source ON source.id=p.run_id
                WHERE a.running>0 AND own.owner_login=$1 AND own.project_id=$2
                GROUP BY 1
            ) people ON people.chat=c.id
        ) last_turn ON true
        CROSS JOIN LATERAL (SELECT nullif(count(*) FILTER (WHERE kind='picture'),0) AS pictures,
            nullif(count(*) FILTER (WHERE kind<>'picture'),0) AS files FROM chat_files
            WHERE conversation_id=c.id AND spec_id IS NULL AND deleted_at IS NULL) added
        ORDER BY c.updated_at DESC,c.id DESC";
    let query = sqlx::query_as::<_, (Uuid, Value)>(&sql)
        .bind(login)
        .bind(pid);
    let rows = if let Some(page) = page {
        query
            .bind(page.role)
            .bind(page.lane)
            .bind(page.before)
            .fetch_all(&app.db)
            .await?
    } else {
        query.bind(selected).fetch_all(&app.db).await?
    };
    if let Some(cid) = selected
        && !rows.iter().any(|r| r.0 == cid)
    {
        return Err(unavailable_link());
    }
    let cid = selected.or_else(|| rows.first().map(|r| r.0));
    let chats: Vec<Uuid> = rows.iter().map(|r| r.0).collect();
    let mut git = crate::github::overview::chats(app, login, &chats).await?;
    let (agents, mut activity) = crate::team::work(&app.db, pid, login, &chats).await?;
    let threads: Vec<_> = rows
        .into_iter()
        .map(|(id, mut chat)| {
            if let Some(items) = activity
                .as_object_mut()
                .and_then(|a| a.remove(&id.to_string()))
            {
                chat["activity"] = items;
            }
            if let Some(git) = git.remove(&id) {
                chat["git"] = json!(git);
            }
            chat
        })
        .collect();
    Ok((cid, threads, agents))
}

async fn turns(
    db: &sqlx::PgPool,
    cid: Option<Uuid>,
    pid: Option<Uuid>,
    login: &str,
    board: Option<&str>,
    before: Option<Uuid>,
    target: Option<Uuid>,
) -> Api<Vec<Value>> {
    Ok(sqlx::query_scalar::<_, Value>(include_str!("turns.sql"))
        .bind(cid)
        .bind(pid)
        .bind(login)
        .bind(board)
        .bind(before)
        .bind(target)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(crate::progress::project)
        .collect())
}

#[derive(Deserialize)]
pub struct Project {
    #[serde(default)]
    create: bool,
    #[serde(default)]
    path: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    dev: String,
    #[serde(default)]
    verify: String,
    target_id: Option<Uuid>,
    registration: Option<crate::environments::Registration>,
    environment_revision: Option<i64>,
    /// Commands: "approve", "full", or null to follow the global default.
    #[serde(default)]
    commands: Value,
}
impl Project {
    fn validate(&mut self) -> Api<()> {
        self.mode = crate::team::mode(&self.mode)?.into();
        self.name = text(&self.name, 120)?.into();
        if let Some(registration) = &self.registration {
            registration.validate()?;
        }
        self.dev = if self.dev.trim().is_empty() {
            "Local"
        } else {
            text(&self.dev, 200)?
        }
        .into();
        if self.verify.contains('\0') || self.verify.len() > 8192 {
            return Err(bad("Verification command is too long or invalid."));
        }
        self.verify = self.verify.trim().into();
        Ok(())
    }
}

pub async fn add_project(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Json(p): Json<Project>,
) -> Api {
    if login != LOCAL {
        return Err(denied());
    }
    let path = std::path::Path::new(text(&p.path, 4096)?);
    if !path.is_absolute() {
        return Err(bad("Use an absolute path on the Subfloor host."));
    }
    let root = if p.create {
        let parent = path.parent().ok_or_else(|| bad("Choose a new folder."))?;
        let leaf = path
            .file_name()
            .ok_or_else(|| bad("Choose a new folder."))?;
        tokio::fs::canonicalize(parent)
            .await
            .map_err(|_| bad("Create the parent folder first."))?
            .join(leaf)
    } else {
        tokio::fs::canonicalize(path)
            .await
            .map_err(|_| bad("Directory unavailable on this host."))?
    };
    if root.starts_with(&app.cfg.state) || app.cfg.state.starts_with(&root) {
        return Err(bad(
            "Choose a folder outside Subfloor’s private state directory.",
        ));
    }
    // Reserve the project and its first machine before creating a new checkout.
    // A conflicting connection or folder should leave no new files behind.
    let mut tx = app.db.begin().await?;
    let value = insert_project(&mut tx, &root, p, &login).await?;
    tx.commit().await?;
    if let Some(id) = value["id"].as_str().and_then(|id| id.parse().ok()) {
        crate::github::found::ask(id);
    }
    app.changed();
    Ok(Json(value))
}

/// The owner's DevOps adds an existing repository root the host has already
/// resolved and checked, with the same rules as the Add project form.
pub(crate) async fn add_existing(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    root: &std::path::Path,
) -> Api<Value> {
    let p = Project {
        create: false,
        path: String::new(),
        name: String::new(),
        mode: String::new(),
        dev: String::new(),
        verify: String::new(),
        target_id: None,
        registration: None,
        environment_revision: None,
        commands: Value::Null,
    };
    insert_project(tx, root, p, LOCAL).await
}

async fn insert_project(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    root: &std::path::Path,
    mut p: Project,
    login: &str,
) -> Api<Value> {
    if p.name.trim().is_empty() {
        p.name = root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
    }
    // A new project starts with the global team size unless it names one.
    if p.mode.is_empty() {
        p.mode = crate::server_defaults::team(&mut **tx).await?;
    }
    p.validate()?;
    let id = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO projects (name,path,mode,dev,verify)
        VALUES ($1,$2,$3,$4,$5) RETURNING id",
    )
    .bind(&p.name)
    .bind(root.to_str().ok_or_else(|| bad("Path must be UTF-8"))?)
    .bind(&p.mode)
    .bind(&p.dev)
    .bind(&p.verify)
    .fetch_one(&mut **tx)
    .await?;
    crate::environments::initialize(tx, id).await?;
    crate::environments::project_target(
        tx,
        id,
        true,
        &p.dev,
        &p.verify,
        p.target_id,
        p.registration.as_ref(),
    )
    .await?;
    if p.create {
        tokio::fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .await
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    conflict(
                        "Folder already exists. Open the existing repository or choose a new path.",
                    )
                } else {
                    bad("Unable to create that folder on the host.")
                }
            })?;
        crate::runner::init_repo(root).await.map_err(|_|bad("Created the folder, but Git initialization failed. Check the directory on the host."))?;
    }
    if !root.join(".git").exists() {
        return Err(bad("Choose the root of a Git repository."));
    }
    crate::runner::validate_repo(root)
        .await
        .map_err(|_| bad("Choose a Git repository with at least one commit."))?;
    let mut value =
        sqlx::query_scalar::<_, Value>("SELECT to_jsonb(p) FROM projects p WHERE id=$1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
    sqlx::query("INSERT INTO members(project_id,login,role) VALUES($1,$2,'admin')")
        .bind(id)
        .bind(login)
        .execute(&mut **tx)
        .await?;
    value["role"] = json!("admin");
    Ok(value)
}

pub async fn edit_project(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(mut p): Json<Project>,
) -> Api {
    access(&app, id, &login, true).await?;
    p.validate()?;
    let mut tx = app.db.begin().await?;
    let rev = sqlx::query_scalar::<_, i64>(
        "SELECT p.environment_revision FROM projects p JOIN members m ON m.project_id=p.id
        WHERE p.id=$1 AND m.login=$2 AND m.role='admin' FOR UPDATE OF p, m",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    if p.environment_revision
        .is_some_and(|expected| expected != rev)
    {
        return Err(conflict(
            "The environment changed. Check the current target in Admin before editing.",
        ));
    }
    crate::environments::project_target(
        &mut tx,
        id,
        login == LOCAL,
        &p.dev,
        &p.verify,
        p.target_id,
        p.registration.as_ref(),
    )
    .await?;
    let commands = crate::commands::project_choice(&p.commands)?;
    let mut value = sqlx::query_scalar::<_, Value>(
        "UPDATE projects SET name=$2,mode=$3,commands=$4 WHERE id=$1 RETURNING to_jsonb(projects)",
    )
    .bind(id)
    .bind(&p.name)
    .bind(&p.mode)
    .bind(commands)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    value["role"] = json!("admin");
    app.changed();
    Ok(Json(value))
}
#[derive(Deserialize, serde::Serialize)]
pub struct Turn {
    request_id: Option<Uuid>,
    // Older clients asked for setup operations with this. An admin's ADM
    // Ask now always has them. Omit false to preserve request hashes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    setup: bool,
    // Only the authenticated maintenance admission path may set this.
    #[serde(skip)]
    maintenance_base: Option<String>,
    #[serde(skip)]
    bot_pr: Option<crate::github::bot_pr::Source>,
    // Retain the old wire spelling for saved request hashes. A legacy
    // request that disclaimed setup still cannot acquire setup authority.
    #[serde(default, rename = "wake_on_jobs")]
    legacy_wake_on_jobs: bool,
    conversation_id: Option<Uuid>,
    prompt: String,
    kind: String,
    role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lane: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    planner_lane: Option<i32>,
    selection: Option<crate::models::Selection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mixed_helpers: Option<Vec<crate::helpers::Choice>>,
    reviewer: Option<crate::models::Selection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    planner: Option<crate::models::Selection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repairs: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_units: Option<u8>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    live_drive: bool,
    /// YOLO: deliver without stopping to ask, then list the liberties taken.
    /// Only on a reviewed sprint or mini-sprint the operator launches.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    yolo: bool,
    expected_environment_revision: Option<i64>,
    expected_plan_revision: Option<i64>,
    feature_id: Option<Uuid>,
    /// The New chat card this chat begins with (src/starters.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    starter: Option<String>,
    /// Added to this message (src/files.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    files: Vec<Uuid>,
    /// The turn whose launch proposal the person confirmed (src/launch.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<Uuid>,
    /// The PLN reply the person used to fill the plain sprint form.
    #[serde(skip_serializing_if = "Option::is_none")]
    plan_reply: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spec_review: Option<crate::planning::specs::Request>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_split: Option<crate::planning::splits::Request>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sprint_go: Option<sprint::Command>,
    #[serde(skip_serializing_if = "Option::is_none")]
    launch: Option<defaults::Launch>,
    /// Whether a sprint or a mini-sprint merges its pull request.
    /// Null leaves it to the project: yes, unless merging deploys there.
    /// Left out, nothing merges: before 0.4.0-alpha.15 the
    /// launch form sent nothing for an unticked box.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    merge_approved: Option<Option<bool>>,
    /// The sprint whose spec was wrong: it stops, and this one keeps its
    /// finished units (src/delivery/linked.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    continues: Option<Uuid>,
    /// A mini-sprint a role started in its chat (src/launch.rs). A request
    /// never carries it.
    #[serde(skip)]
    mini: bool,
    /// A late answer wakes the same temporary worker in its checkout.
    /// Only the host can supply the original mini-sprint.
    #[serde(skip)]
    pub(crate) mini_return: Option<Uuid>,
    /// The host brings something back to its chat, which opens a closed one
    /// again. A request never carries it.
    #[serde(skip)]
    returns: bool,
}

/// Tells a field that is null from one that is left out.
fn present<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Option<bool>>, D::Error> {
    Option::deserialize(value).map(Some)
}

/// What a mini-sprint starts with.
pub(crate) struct Mini {
    /// The turn whose reply started it: it starts one.
    pub from: Uuid,
    pub prompt: String,
    pub dev: crate::models::Selection,
    pub reviewer: crate::models::Selection,
    /// PLN's own mini-sprint, which it concludes with a spec and docs.
    pub planner: Option<crate::models::Selection>,
    pub repairs: bool,
    pub live_drive: bool,
    pub yolo: bool,
    pub merge: Option<bool>,
}

// The unique insert waits for a concurrent submit to commit or roll back.
// On conflict use a new statement so the winning run is visible. Compare the
// submitted choices before resolving mutable presets and project revisions.
async fn reserve_run(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    login: &str,
    turn: &Turn,
    run: Uuid,
) -> Api<Option<Json<Value>>> {
    let Some(key) = turn.request_id else {
        return Ok(None);
    };
    let payload = serde_json::to_vec(turn).expect("serializable run request");
    let inserted = sqlx::query(
        "INSERT INTO run_requests(project_id,login,request_id,payload_hash,run_id,sprint_go)
         VALUES($1,$2,$3,sha256($4),$5,$6) ON CONFLICT (project_id,login,request_id) DO NOTHING",
    )
    .bind(project)
    .bind(login)
    .bind(key)
    .bind(&payload)
    .bind(run)
    .bind(turn.sprint_go.is_some())
    .execute(&mut **tx)
    .await?;
    if inserted.rows_affected() > 0 {
        return Ok(None);
    }
    let receipt = sqlx::query_scalar(
        "SELECT jsonb_build_object('id',r.id,'conversation_id',c.id)
         FROM run_requests q JOIN runs r ON r.id=q.run_id
         JOIN conversations c ON c.id=r.conversation_id AND c.project_id=q.project_id AND c.owner_login=q.login
         WHERE q.project_id=$1 AND q.login=$2 AND q.request_id=$3 AND q.payload_hash=sha256($4)",
    )
    .bind(project)
    .bind(login)
    .bind(key)
    .bind(payload)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("This request ID was already used for a different assignment."))?;
    Ok(Some(Json(receipt)))
}

pub(crate) fn wants_references(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("x-subfloor-references")
        .is_some_and(|v| v == "1")
}

pub async fn submit(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Extension(crate::auth::LocalConnection(local)): Extension<crate::auth::LocalConnection>,
    Path(id): Path<Uuid>,
    headers: axum::http::HeaderMap,
    Json(t): Json<Turn>,
) -> Api {
    if !local
        && (matches!(t.sprint_go, Some(sprint::Command::Cli { .. }))
            || matches!(t.launch, Some(defaults::Launch::Cli { .. })))
    {
        return Err(denied());
    }
    // Read any model list now: it can start a CLI.
    crate::models::defaults::warm(&app, &login).await;
    let mut tx = app.db.begin().await?;
    let sent = t.prompt.clone();
    let before = t.continues;
    let mut receipt = enqueue(&app, &mut tx, id, &login, t, Uuid::new_v4()).await?;
    // Keep the original two-field receipt by default. A caller can request
    // the same private labels on the first submit and any exact retry.
    if wants_references(&headers) {
        receipt.0 = sqlx::query_scalar(
            "SELECT $1::jsonb||coalesce((
                SELECT jsonb_strip_nulls(jsonb_build_object('work_ref',work_ref,'feature_ref',feature_ref))
                FROM work_references WHERE project_id=$2 AND owner_login=$3
                    AND run_id=($1->>'id')::uuid AND conversation_id=($1->>'conversation_id')::uuid
             ),'{}'::jsonb)",
        )
        .bind(&receipt.0)
        .bind(id)
        .bind(&login)
        .fetch_one(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if let Some(before) = before {
        crate::delivery::linked::replaced(&app, before).await?;
    }
    // A key pasted into a chat is an exposure too. The message is unchanged.
    let uuid = |key: &str| receipt.0[key].as_str().and_then(|s| s.parse().ok());
    crate::vault::detect::seen(
        crate::vault::detect::At::new("chat message", crate::vault::detect::Direction::Person)
            .scope(crate::vault::detect::Scope {
                project: Some(id),
                chat: uuid("conversation_id"),
                run: uuid("id"),
            }),
        &sent,
    );
    // Queue membership affects the visible position of other operators' turns.
    app.changed();
    Ok(receipt)
}

impl Turn {
    /// A follow-up in the same chat that keeps the previous turn's lead.
    pub(crate) fn follow_up(
        conversation: Uuid,
        kind: String,
        prompt: String,
        selection: crate::models::Selection,
    ) -> Self {
        Self {
            conversation_id: Some(conversation),
            kind,
            selection: Some(selection),
            reviewer: None,
            repairs: None,
            live_drive: false,
            maintenance_base: None,
            bot_pr: None,
            returns: true,
            ..Self::maintenance(
                prompt,
                crate::models::Selection::default(),
                String::new(),
                false,
                None,
            )
        }
    }

    /// The person's own submission, with a retry key like a message has.
    pub(crate) fn by_person(self) -> Self {
        Self {
            request_id: Some(Uuid::new_v4()),
            ..self
        }
    }

    /// Answers to questions whose chat is gone: a new Ask with that role.
    pub(crate) fn answered(role: &str, prompt: String) -> Self {
        Self {
            role: Some(role.into()),
            kind: "ask".into(),
            selection: None,
            maintenance_base: None,
            reviewer: None,
            repairs: None,
            bot_pr: None,
            returns: true,
            ..Self::maintenance(
                prompt,
                crate::models::Selection::default(),
                String::new(),
                false,
                None,
            )
        }
    }

    /// A mini-sprint in a DEV chat of its own.
    pub(crate) fn mini_sprint(mini: Mini) -> Self {
        Self {
            request_id: Some(mini.from),
            proposal: Some(mini.from),
            role: Some("DEV".into()),
            selection: Some(mini.dev),
            reviewer: Some(mini.reviewer),
            planner: mini.planner,
            repairs: Some(u8::from(mini.repairs)),
            live_drive: mini.live_drive,
            yolo: mini.yolo,
            merge_approved: Some(mini.merge),
            mini: true,
            maintenance_base: None,
            ..Self::maintenance(
                mini.prompt,
                crate::models::Selection::default(),
                String::new(),
                false,
                None,
            )
        }
    }

    /// The same turn as reviewed work.
    pub(crate) fn reviewed(mut self, reviewer: crate::models::Selection) -> Self {
        self.reviewer = Some(reviewer);
        self
    }

    /// With the repairs, YOLO and Live drive of the work it goes on with.
    pub(crate) fn on_terms(mut self, repairs: u8, yolo: bool, live_drive: bool) -> Self {
        (self.repairs, self.yolo, self.live_drive) = (Some(repairs), yolo, live_drive);
        self
    }

    /// Whether a launch request reads an on/off field of this name, so a
    /// role's proposal can carry a switch only if a launch would take it.
    /// Setup is not a switch on a Build or a Sprint.
    pub(crate) fn has_switch(key: &str) -> bool {
        !matches!(key, "setup" | "wake_on_jobs")
            && serde_json::from_value::<Self>(json!({"prompt":"","kind":"build",key:true}))
                .ok()
                .and_then(|turn| serde_json::to_value(turn).ok())
                .is_some_and(|turn| turn[key] == true)
    }

    pub(crate) fn maintenance(
        prompt: String,
        lead: crate::models::Selection,
        base: String,
        drive: bool,
        bot_pr: Option<crate::github::bot_pr::Source>,
    ) -> Self {
        Self {
            request_id: None,
            setup: false,
            maintenance_base: Some(base),
            bot_pr,
            mixed_helpers: None,
            legacy_wake_on_jobs: false,
            conversation_id: None,
            prompt,
            kind: "build".into(),
            role: None,
            lane: None,
            planner_lane: None,
            selection: Some(lead),
            reviewer: Some(crate::models::Selection::medium(None)),
            planner: None,
            repairs: Some(1),
            max_units: None,
            live_drive: drive,
            yolo: false,
            expected_environment_revision: None,
            expected_plan_revision: None,
            feature_id: None,
            starter: None,
            files: Vec::new(),
            proposal: None,
            plan_reply: None,
            spec_review: None,
            stream_split: None,
            sprint_go: None,
            launch: None,
            merge_approved: None,
            continues: None,
            mini: false,
            mini_return: None,
            returns: false,
        }
    }
}

// Commit the run, its private conversation and any maintenance authorization
// together. Both entry points share every membership, target and role check.
pub(crate) async fn enqueue(
    app: &App,
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    login: &str,
    mut t: Turn,
    rid: Uuid,
) -> Api {
    let (mode, dev, verify, environment, plan, admin_grant) =
        sqlx::query_as::<_, (String, String, String, i64, i64, Option<Uuid>)>(
            "SELECT p.mode,p.dev,p.verify,p.environment_revision,p.plan_revision,
                    CASE WHEN m.role='admin' THEN m.grant_id END FROM projects p
        JOIN members m ON m.project_id=p.id WHERE p.id=$1 AND m.login=$2 FOR SHARE",
        )
        .bind(id)
        .bind(login)
        .fetch_one(&mut **tx)
        .await?;
    if t.setup {
        admin_grant.ok_or_else(denied)?;
        if t.request_id.is_none_or(|key| key.is_nil())
            || t.kind != "ask"
            || t.role.as_deref().is_some_and(|role| role != "ADM")
            || t.sprint_go.is_some()
            || t.spec_review.is_some()
            || t.stream_split.is_some()
            || t.legacy_wake_on_jobs
        {
            return Err(bad("Send a setup request from ADM with a request ID."));
        }
    }
    if let Some(receipt) = reserve_run(tx, id, login, &t, rid).await? {
        return Ok(receipt);
    }
    let command = t.sprint_go.is_some();
    let cli = matches!(t.launch, Some(defaults::Launch::Cli { .. }));
    if cli && t.kind == "sprint" && !command {
        return Err(bad("Use sf sprint with a project and a feature number."));
    }
    if let Some(go) = t.sprint_go.take() {
        if !team(&mode) {
            return Err(bad("Sprints require Team mode."));
        }
        go.prepare(app, tx, id, login, &mut t).await?;
    }
    let launch = t.launch.take();
    if let Some(launch) = &launch {
        launch.prepare(app, tx, id, login, &mut t).await?;
    }
    let new_ask = t.kind == "ask"
        && t.request_id.is_some()
        && t.conversation_id.is_none()
        && t.feature_id.is_none()
        && t.prompt.is_empty()
        && t.max_units.is_none();
    let source = if let Some(review) = &t.spec_review {
        if !new_ask || t.role.as_deref() != Some("REV") || t.stream_split.is_some() {
            return Err(bad("Send a spec review from Docs as a new REV Ask."));
        }
        Some(review.source(tx, id).await?)
    } else if let Some(split) = &t.stream_split {
        if !team(&mode)
            || !new_ask
            || t.role.as_deref() != Some("PLN")
            || t.expected_plan_revision.is_none()
        {
            return Err(bad("Ask PLN for a split from the Team roadmap."));
        }
        Some(split.source(tx, id, login, rid).await?)
    } else {
        None
    };
    // Files and a quick start need no words. What is sent then is the host's.
    let start = t.starter.as_deref().and_then(crate::starters::start);
    let unspoken =
        source.is_none() && t.prompt.trim().is_empty() && (start.is_some() || !t.files.is_empty());
    let prompt = match (&source, start) {
        (Some(source), _) => &*source.prompt,
        (None, Some(start)) if unspoken && t.files.is_empty() => start.opening,
        (None, Some(start)) if unspoken => start.shown,
        (None, None) if unspoken => crate::files::SILENT,
        _ => text(&t.prompt, 32768)?,
    };
    if source.is_some() && !t.files.is_empty() {
        return Err(bad("Add files in the chat instead."));
    }
    if !matches!(t.kind.as_str(), "ask" | "build" | "sprint") {
        return Err(bad("Select Ask, Build or Sprint."));
    }
    // The project lock pins the selected machine. Serialize new assignments
    // with maintenance after honoring retries and before touching the chat.
    if t.kind != "ask"
        && sqlx::query_scalar::<_, bool>(
            "SELECT s.paused OR s.setup_until>statement_timestamp() FROM projects p JOIN machine_maintenance s ON s.machine_id=p.machine_id
             WHERE p.id=$1 FOR SHARE OF s",
        )
        .bind(id)
        .fetch_one(&mut **tx)
        .await?
    {
        return Err(conflict(
            "New Builds and Sprints are paused for maintenance or a setup test on this dev machine. Use Ask or contact your project admin.",
        ));
    }
    if t.expected_environment_revision
        .is_some_and(|seen| seen != environment)
        || t.expected_plan_revision.is_some_and(|seen| seen != plan)
    {
        return Err(conflict(
            "The plan or dev target changed. Review the current scope and check before launching.",
        ));
    }
    if t.starter.is_some()
        && (t.conversation_id.is_some()
            || source.is_some()
            || start.is_none_or(|s| s.kind != t.kind))
    {
        return Err(bad("A quick start begins a new chat."));
    }
    let (cid, role) = if let Some(cid) = t.conversation_id {
        // The next actual submission reopens a closed transcript in the
        // same transaction as the turn. Browsing it never reopens anything.
        let (cid, role) = sqlx::query_as::<_, (Uuid, String)>(
            "UPDATE conversations SET updated_at=now(),closed_at=NULL WHERE id=$1 AND project_id=$2
            AND owner_login=$3 AND role<>'OPS' RETURNING id,role",
        )
        .bind(cid)
        .bind(id)
        .bind(login)
        .fetch_one(&mut **tx)
        .await?;
        (cid, role)
    } else {
        let role = t.role.as_deref().unwrap_or("DEV");
        if !matches!(role, "ADM" | "DEV" | "PLN" | "REV") {
            return Err(bad("Choose PLN, DEV, REV or ADM."));
        }
        if let Some(key) = &t.starter
            && !crate::starters::available(key, role, admin_grant.is_some())
        {
            return Err(bad("That quick start is not available here."));
        }
        // Generated review and split titles are already bounded by their
        // source records. Preserve the full label, including the parent.
        let silent = if unspoken {
            crate::files::name(tx, login, t.files.first()).await?
        } else {
            None
        };
        let silent = silent.or(start.filter(|_| unspoken).map(|s| s.title.to_owned()));
        let title = source.as_ref().map_or_else(
            || {
                silent
                    .as_deref()
                    .unwrap_or(prompt)
                    .lines()
                    .next()
                    .unwrap()
                    .chars()
                    .take(78)
                    .collect::<String>()
            },
            |s| s.chat_title.clone(),
        );
        sqlx::query_as::<_,(Uuid,String)>("INSERT INTO conversations (project_id,owner_login,title,role,starter) VALUES ($1,$2,$3,$4,$5) RETURNING id,role")
            .bind(id).bind(login).bind(title)
            .bind(role).bind(&t.starter).fetch_one(&mut **tx).await?
    };
    if (t.setup || t.role.as_deref() == Some("ADM")) && role != "ADM" {
        return Err(bad("Choose an ADM conversation for this request."));
    }
    if launch.is_some() && t.role.as_ref() != Some(&role) {
        return Err(conflict(
            "The chat role changed. Check the current conversation.",
        ));
    }
    if (t.kind != "ask" && role != "DEV") || (t.kind == "sprint" && !team(&mode)) {
        return Err(bad("Build with DEV. Sprints require Team mode."));
    }
    if !t.mini && t.mini_return.is_none() {
        crate::team::seat(tx, cid, t.lane, t.returns).await?;
    }
    if let Some(lane) = t.planner_lane
        && (t.kind!="sprint" || t.planner.is_none()
        || !sqlx::query_scalar::<_,bool>(
            "SELECT EXISTS(SELECT FROM project_seats WHERE project_id=$1 AND role='PLN' AND lane=$2 AND state='open')"
        ).bind(id).bind(lane).fetch_one(&mut **tx).await?)
    {
        return Err(conflict("Select an available planner for this sprint."));
    }
    let feature_id = if t.conversation_id.is_some() {
        let (linked, last, active) = sqlx::query_as::<_, (Option<Uuid>, Uuid, bool)>(
            "SELECT feature_id,id,status IN ('running','queued') FROM runs
             WHERE conversation_id=$1 ORDER BY created_at DESC,id DESC LIMIT 1",
        )
        .bind(cid)
        .fetch_one(&mut **tx)
        .await?;
        if let Some(defaults::Launch::Preview(view)) = &launch
            && (view.from_run != Some(last) || active)
        {
            return Err(conflict(
                "This chat changed or is busy. Review the latest turn before sending.",
            ));
        }
        if t.feature_id.is_some() && t.feature_id != linked {
            return Err(bad("Start a separate chat for a different feature."));
        }
        linked
    } else {
        source.as_ref().map_or(t.feature_id, |s| s.feature_id)
    };
    let mut scope = None;
    if let Some(feature) = feature_id {
        if matches!(launch, Some(defaults::Launch::Preview(_)))
            && t.kind != "ask"
            && t.expected_plan_revision.is_none()
        {
            return Err(bad("Review the linked feature before launching."));
        }
        if t.kind == "sprint" {
            sprint::reserve(tx, id, feature, command).await?;
        }
        scope = Some(crate::planning::snapshot(tx, id, feature, source.is_none()).await?);
    }
    let max_units = t.max_units.unwrap_or(1);
    if !(1..=crate::delivery::MAX_UNITS).contains(&max_units)
        || (max_units > 1 && (t.planner.is_none() || t.kind != "sprint"))
    {
        return Err(bad(
            "Choose one to ten work units. Multiple units require a planned Team sprint.",
        ));
    }
    if t.yolo
        && (t.reviewer.is_none()
            || !matches!(t.kind.as_str(), "build" | "sprint")
            || t.maintenance_base.is_some()
            || t.bot_pr.is_some())
    {
        return Err(bad(
            "YOLO needs a sprint or mini-sprint with independent review.",
        ));
    }
    // A reviewed Build in the chat of a sprint's unit that stopped goes on
    // with that unit.
    let unit = if t.reviewer.is_some() && t.kind == "build" && t.conversation_id.is_some() {
        crate::conductor::parallel::unit_of(tx, cid).await?
    } else {
        None
    };
    let (sprint, item) = unit.as_ref().map(|(s, i, ..)| (*s, *i)).unzip();
    if t.continues.is_some()
        && (t.kind != "sprint" || t.planner.is_none() || t.conversation_id.is_some())
    {
        return Err(bad("Go on from a sprint with a new planned sprint."));
    }
    let mut delivery = None;
    if let Some(reviewer) = t.reviewer.as_ref() {
        if t.kind == "ask" {
            return Err(bad("Choose Build or Sprint for independent review."));
        }
        if verify.trim().is_empty() {
            return Err(bad("Save a dev check before launching independent review."));
        }
        let options = crate::delivery::Options {
            reviewer,
            planner: t.planner.as_ref(),
            repairs: t.repairs,
            max_units,
            drive: t.live_drive,
            quick: t.kind == "build",
            mini: t.mini,
            yolo: t.yolo,
        };
        let mut plan =
            crate::delivery::plan(app, tx, id, login, feature_id, prompt, options).await?;
        plan.maintenance_base = t.maintenance_base.clone();
        plan.bot_pr = t.bot_pr.take();
        if let Some((_, _, before, task)) = unit {
            plan.go_on_with(before, task);
        }
        if let Some(before) = t.continues {
            plan.link(tx, id, login, before).await?;
        }
        delivery = Some(sqlx::types::Json(plan));
    } else if t.live_drive || t.planner.is_some() || t.repairs.is_some() {
        return Err(bad(
            "Select an independent reviewer to authorize this handoff.",
        ));
    }
    // What an admin asks in their own ADM chat can end in one setup
    // operation. It takes the person's own message with a retry key: never a
    // follow-up the host queued, or a turn another role's message woke.
    let setup_grant = admin_grant.filter(|_| {
        role == "ADM"
            && t.kind == "ask"
            && t.request_id.is_some_and(|key| !key.is_nil())
            && !t.legacy_wake_on_jobs
    });
    // Only ordinary submissions get a job follow-up. Delivery and setup
    // own their next steps; host-generated turns keep the column default.
    let job_follow_up = delivery.is_none()
        && setup_grant.is_none()
        && source.is_none()
        && !t.returns
        && t.maintenance_base.is_none();
    let decisions = delivery
        .as_ref()
        .and_then(|plan| plan.decision_ids.as_deref())
        .unwrap_or_default();
    sqlx::query("INSERT INTO runs
        (conversation_id,prompt,kind,dev,verify,feature_id,feature_context,machine_id,environment_revision,packs,pack_versions,revit_year,delivery,id,session_decisions,named_checks,setup_grant,sprint_run,sprint_item,unspoken,job_follow_up,planner_lane,temporary_mini,mini_return)
        SELECT $1,$2,$3,$4,$5,$6,$7,p.machine_id,p.environment_revision,e.packs,e.pack_versions,e.revit_year,$9,$10,$11,
               CASE WHEN $3='ask' THEN '[]'::jsonb ELSE e.named_checks END,$12,$13,$14,$15,$16,$17,$18,$19
        FROM projects p JOIN project_environments e ON e.project_id=p.id AND e.machine_id=p.machine_id
        WHERE p.id=$8 RETURNING id")
        .bind(cid).bind(prompt).bind(&t.kind).bind(dev).bind(verify).bind(feature_id).bind(&scope).bind(id).bind(&delivery).bind(rid).bind(decisions).bind(setup_grant).bind(sprint).bind(item).bind(unspoken).bind(job_follow_up).bind(t.planner_lane).bind(t.mini).bind(t.mini_return)
        .fetch_one(&mut **tx).await?;
    let to = crate::files::Message {
        project: id,
        conversation: cid,
        run: rid,
        input: None,
    };
    crate::files::attach(tx, login, to, &t.files).await?;
    if let Some(item) = item {
        crate::conductor::parallel::takes_over(tx, item, rid).await?;
    }
    if let (Some(plan), Some(feature), Some(scope)) = (&delivery, feature_id, &scope) {
        let shown = format!("{scope}{}", plan.decisions);
        crate::planning::scope::save(tx, id, feature, rid, &shown).await?;
    }
    if let Some(review) = &t.spec_review {
        review.bind(tx, id, rid).await?;
    }
    if let Some(reply) = t.plan_reply {
        if t.kind != "sprint"
            || t.request_id.is_none_or(|key| key.is_nil())
            || t.proposal.is_some()
            || t.conversation_id.is_some()
            || !matches!(launch, Some(defaults::Launch::Preview(_)))
        {
            return Err(bad("Use the sprint form to start from a planner reply."));
        }
        crate::launch::from_plan(tx, id, login, reply, rid).await?;
    }
    if let Some(proposal) = t.proposal {
        if t.kind == "ask" || t.request_id.is_none_or(|key| key.is_nil()) {
            return Err(bad("Start a Build or a Sprint from the launch form."));
        }
        crate::launch::launched(tx, id, login, proposal, rid).await?;
    }
    // Merging is part of a sprint and a mini-sprint. Anything else merges on
    // the person's word for its own pull request.
    let sprints = delivery
        .as_ref()
        .is_some_and(|plan| t.kind == "sprint" || plan.is_mini());
    if t.merge_approved == Some(Some(true)) && !sprints {
        return Err(bad(
            "Merge when verified needs a reviewed sprint or mini-sprint.",
        ));
    }
    if sprints {
        crate::github::merge::launch_grant(
            tx,
            id,
            rid,
            login,
            t.merge_approved.unwrap_or(Some(false)),
        )
        .await?;
    }
    crate::models::assign(app, tx, id, login, &role, rid, t.selection.as_ref()).await?;
    if let Some(choices) = &t.mixed_helpers {
        if t.request_id.is_none_or(|key| key.is_nil())
            || !matches!(t.kind.as_str(), "ask" | "build")
            || t.maintenance_base.is_some()
        {
            return Err(bad("Choose subagent presets for a Build or an Ask."));
        }
        crate::helpers::authorize(app, tx, id, login, rid, choices).await?;
    } else if role == "REV" && t.kind == "ask" {
        crate::helpers::attackers(app, tx, login, rid, prompt).await?;
    }
    Ok(Json(json!({"id":rid,"conversation_id":cid})))
}

// Only the two transient text fields can be applied without reloading state.
// An input boundary, cancellation or missing grant requires a full refresh.
pub async fn activity(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    let value = sqlx::query_scalar(
        "SELECT jsonb_build_object('id',r.id,'conversation_id',c.id,'input_open',r.input_open,
             'active_unit',r.delivery->'active_unit','progress',r.progress,'live_message',r.live_message)
         FROM runs r JOIN conversations c ON r.conversation_id=c.id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND r.status='running' AND NOT r.cancel_requested",
    )
    .bind(id)
    .bind(login)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(value))
}

pub async fn cancel(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    cancel_run(&app, &login, id).await?;
    ok()
}

/// Cancel one of the operator's own runs. The route and DevOps share it.
pub(crate) async fn cancel_run(app: &App, login: &str, id: Uuid) -> Api<()> {
    let changed: Option<Uuid> = sqlx::query_scalar("UPDATE runs SET cancel_requested=true,
        progress=CASE status WHEN 'running' THEN 'Stopping…' ELSE 'Cancelled' END,
        finished_at=CASE WHEN status<>'running' THEN now() END,
        question=CASE status WHEN 'blocked' THEN NULL ELSE question END,
        status=CASE status WHEN 'running' THEN 'running' ELSE 'cancelled' END
        FROM conversations c
        WHERE c.id=runs.conversation_id AND c.owner_login=$1 AND runs.id=$2
          AND (status IN ('queued','running') OR (status='blocked'
               AND (resume_at IS NOT NULL OR runs.delivery->>'stage'='escalated')))
          AND (EXISTS(SELECT FROM members m WHERE m.project_id=c.project_id AND m.login=c.owner_login)
               OR (c.project_id IS NULL AND c.role='OPS' AND c.owner_login=$3))
        RETURNING runs.conversation_id")
        .bind(login).bind(id).bind(LOCAL).fetch_optional(&app.db).await?;
    let Some(conversation) = changed else {
        return Err(conflict("No active run to cancel."));
    };
    crate::scheduler::interrupt(id);
    crate::conductor::parallel::stop_units(app, id).await?;
    // Research the conversation started keeps running after a turn ends,
    // but not after the operator cancels it.
    crate::research::stop_conversation(app, login, conversation).await?;
    app.changed();
    Ok(())
}

#[derive(Deserialize)]
pub struct Patch {
    round: Option<i32>,
}

pub async fn patch(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Query(query): Query<Patch>,
) -> Api<Response> {
    let diff = sqlx::query_scalar::<_, Option<String>>(
        "SELECT CASE WHEN $3::int IS NULL OR jsonb_array_length(r.delivery->'rounds')=$3
            THEN nullif(r.diff,'') ELSE d.diff END
         FROM runs r JOIN conversations c ON r.conversation_id=c.id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         LEFT JOIN delivery_patches d ON d.run_id=r.id AND d.round=$3
         WHERE r.id=$1 AND c.owner_login=$2 AND
            ($3 IS NULL OR $3 BETWEEN 1 AND jsonb_array_length(r.delivery->'rounds'))",
    )
    .bind(id)
    .bind(login)
    .bind(query.round)
    .fetch_one(&app.db)
    .await?
    .ok_or_else(crate::missing)?;
    let suffix = query
        .round
        .map(|n| format!("-round-{n}"))
        .unwrap_or_default();
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"subfloor-{id}{suffix}.patch\""),
            ),
        ],
        diff,
    )
        .into_response())
}

/// What the server saved of a merged run's worktree before it removed it.
pub async fn leftover(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((id, leftover)): Path<(Uuid, Uuid)>,
) -> Api<Response> {
    let patch = sqlx::query_scalar::<_, Vec<u8>>(
        "SELECT l.patch FROM worktree_leftovers l JOIN runs r ON r.id=l.run_id
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE l.id=$1 AND r.id=$2 AND c.owner_login=$3 AND l.patch IS NOT NULL",
    )
    .bind(leftover)
    .bind(id)
    .bind(login)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(crate::missing)?;
    let name = format!("attachment; filename=\"subfloor-{id}-left.patch\"");
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_DISPOSITION, name),
        ],
        patch,
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct Decision {
    pub(crate) body: String,
    pub(crate) supersedes: Option<Uuid>,
}

// The caller holds the same project lock as feature editors. Publish first
// so only competing proposals become obsolete. All changes commit together.
// `ended` is what a shell's submission of it is recorded as (`decisions`).
pub(crate) async fn publish(
    tx: &mut Transaction<'_, Postgres>,
    pid: Uuid,
    id: Uuid,
    login: &str,
    ended: crate::decisions::Published,
) -> Api<()> {
    // Also covers bulk acceptance and older clients. Consolidation publishes
    // fresh, reviewed wording, never the incomplete proposal itself.
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM decisions WHERE id=$1 AND project_id=$2
         AND status='proposed' AND decision_review(id) IS NOT NULL)",
    )
    .bind(id)
    .bind(pid)
    .fetch_one(&mut **tx)
    .await?
    {
        return Err(conflict(
            "Review this change with the related decisions before publishing.",
        ));
    }
    // A hand-written proposal has no submission or Jev review. Its
    // timing can still have changed in Filing since it was proposed.
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM decisions d JOIN decisions old ON old.id=d.supersedes
         WHERE d.id=$1 AND d.project_id=$2 AND d.status='proposed' AND d.later AND NOT old.later)",
    )
    .bind(id)
    .bind(pid)
    .fetch_one(&mut **tx)
    .await?
    {
        return Err(conflict(
            "A Later proposal cannot replace a decision in force now. Check its filing.",
        ));
    }
    // Its links change features in this person's name.
    crate::teammates::acting(tx, login, None).await?;
    // Read while it is a proposal: the links it brings, and those of the
    // decisions it replaces.
    let links: Vec<Uuid> = sqlx::query_scalar("SELECT feature_id FROM decision_features($1)")
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
    let parent = sqlx::query_scalar::<_, Option<Uuid>>(
        "UPDATE decisions SET status='active',accepted_by=$3
         WHERE id=$1 AND project_id=$2 AND status='proposed' RETURNING supersedes",
    )
    .bind(id)
    .bind(pid)
    .bind(login)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("This proposal is no longer pending."))?;
    let mut change = crate::decisions::Replaced::default();
    if let Some(parent) = parent {
        // Remember only the affected edges, before the view hides retired
        // secondary targets. Other changes to these proposals stay intact.
        change.guarded = sqlx::query_as(
            "SELECT d.id,r.replaces,r.replaces IS NOT DISTINCT FROM d.supersedes FROM decisions d
             JOIN decision_replaces r ON r.decision_id=d.id
             WHERE d.project_id=$1 AND d.status='proposed' AND decision_review(d.id) IS NOT NULL
               AND r.replaces IN (SELECT replaces FROM decision_replaces WHERE decision_id=$2)",
        )
        .bind(pid)
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
        sqlx::query(
            "UPDATE decisions SET status='superseded'
             WHERE id=$1 AND project_id=$2 AND status='active' RETURNING id",
        )
        .bind(parent)
        .bind(pid)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| conflict("The original decision is no longer active."))?;
        // The others it replaces, unless one is gone already.
        change.retired = sqlx::query_scalar(
            "WITH retired AS (
                UPDATE decisions SET status='superseded'
                WHERE id IN (SELECT retires FROM decision_retires WHERE decision_id=$1)
                  AND project_id=$2 AND status='active' RETURNING id
             ), kept AS (
                DELETE FROM decision_retires
                WHERE decision_id=$1 AND retires NOT IN (SELECT id FROM retired)
             )
             SELECT id FROM retired",
        )
        .bind(id)
        .bind(pid)
        .fetch_all(&mut **tx)
        .await?;
        change.retired.push(parent);
        // Keep flagged proposals open against the new wording. Ordinary
        // competing proposals still go into history as before.
        if !change.guarded.is_empty() {
            let pending: Vec<_> = change.guarded.iter().map(|g| g.0).collect();
            sqlx::query(
                "UPDATE decisions SET supersedes=$1 WHERE id=ANY($2) AND supersedes=ANY($3)",
            )
            .bind(id)
            .bind(&pending)
            .bind(&change.retired)
            .execute(&mut **tx)
            .await?;
            sqlx::query(
                "WITH moved AS (
                    DELETE FROM decision_retires r USING decisions d
                    WHERE d.id=r.decision_id AND r.retires=ANY($2) AND d.id=ANY($3)
                    RETURNING d.id,d.supersedes
                 ) INSERT INTO decision_retires(decision_id,retires)
                   SELECT id,$1 FROM moved WHERE supersedes IS DISTINCT FROM $1 ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(&change.retired)
            .bind(&pending)
            .execute(&mut **tx)
            .await?;
        }
        change.proposals = sqlx::query_scalar(
            "UPDATE decisions SET status='obsolete'
             WHERE supersedes=ANY($1) AND project_id=$2 AND status='proposed' RETURNING id",
        )
        .bind(&change.retired)
        .bind(pid)
        .fetch_all(&mut **tx)
        .await?;
        change.links = sqlx::query_as(
            "SELECT feature_id,decision_id FROM feature_decisions WHERE decision_id=ANY($1)",
        )
        .bind(&change.retired)
        .fetch_all(&mut **tx)
        .await?;
    } else {
        crate::legacy::link_accepted(tx, pid, id).await?;
    }
    let links: Vec<_> = links.into_iter().map(|feature| (feature, id)).collect();
    crate::decisions::relink(tx, pid, &change.links, &links).await?;
    crate::decisions::published(tx, id, login, ended, &change).await
}

pub async fn decide(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(d): Json<Decision>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let (id, _) = decide_in(&mut tx, pid, &login, d).await?;
    decision_receipt(&app, tx, id).await
}

/// Record a decision for `login`: an admin publishes it, a member proposes
/// it. Returns the decision and whether it was published. This is the
/// person's own form; a shell submits through `decisions` instead.
async fn decide_in(
    tx: &mut Transaction<'_, Postgres>,
    pid: Uuid,
    login: &str,
    d: Decision,
) -> Api<(Uuid, bool)> {
    let admin = decision_admin(tx, pid, login).await?;
    let id = propose(tx, pid, login, &d.body, d.supersedes).await?;
    if admin {
        publish(tx, pid, id, login, crate::decisions::Published::Accepted).await?;
    }
    Ok((id, admin))
}

/// Lock the project like feature editors. Whether `login` is its admin.
pub(crate) async fn decision_admin(
    tx: &mut Transaction<'_, Postgres>,
    pid: Uuid,
    login: &str,
) -> Api<bool> {
    Ok(sqlx::query_scalar(
        "SELECT m.role='admin' FROM projects p JOIN members m ON m.project_id=p.id
         WHERE p.id=$1 AND m.login=$2 FOR UPDATE OF p FOR SHARE OF m",
    )
    .bind(pid)
    .bind(login)
    .fetch_one(&mut **tx)
    .await?)
}

/// A new proposal, replacing an active decision or none.
pub(crate) async fn propose(
    tx: &mut Transaction<'_, Postgres>,
    pid: Uuid,
    login: &str,
    body: &str,
    supersedes: Option<Uuid>,
) -> Api<Uuid> {
    sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO decisions(project_id,author,body,status,supersedes)
         SELECT $1,$2,$3,'proposed',$4 WHERE $4::uuid IS NULL OR EXISTS(
             SELECT FROM decisions WHERE project_id=$1 AND id=$4 AND status='active')
         RETURNING id",
    )
    .bind(pid)
    .bind(login)
    .bind(text(body, 4096)?)
    .bind(supersedes)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("The original decision is no longer active."))
}

pub(crate) async fn decision_receipt(
    app: &App,
    mut tx: Transaction<'_, Postgres>,
    id: Uuid,
) -> Api {
    let receipt = sqlx::query_scalar(
        "SELECT jsonb_build_object('ok',true,'id',d.id,'number',n.number,'title',decision_title(d.body))
         FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id WHERE d.id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    app.changed();
    Ok(Json(receipt))
}

pub async fn accept(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let pid = sqlx::query_scalar::<_, Uuid>(
        "SELECT p.id FROM projects p JOIN members m ON m.project_id=p.id
         JOIN decisions d ON d.project_id=p.id
         WHERE d.id=$1 AND m.login=$2 AND m.role='admin' FOR UPDATE OF p FOR SHARE OF m",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    let ended = crate::decisions::Published::Accepted;
    publish(&mut tx, pid, id, &login, ended).await?;
    decision_receipt(&app, tx, id).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    ids: Vec<Uuid>,
}
const BATCH_LIMIT: usize = 500;

// The workspace lists at most 500 decisions, so one batch never needs more.
fn batch_ids(ids: Vec<Uuid>) -> Api<Vec<Uuid>> {
    if ids.is_empty() || ids.len() > BATCH_LIMIT {
        return Err(bad("Choose 1 to 500 decisions."));
    }
    let mut seen = std::collections::HashSet::new();
    Ok(ids.into_iter().filter(|id| seen.insert(*id)).collect())
}

/// Accept many proposals in one request, with the single action's admin check.
/// Each proposal commits or rolls back by itself: one that is no longer
/// pending (or is not in this project) is reported in `skipped`, the rest land.
pub async fn accept_many(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(batch): Json<Batch>,
) -> Api {
    let ids = batch_ids(batch.ids)?;
    let mut tx = app.db.begin().await?;
    sqlx::query_scalar::<_, Uuid>(
        "SELECT p.id FROM projects p JOIN members m ON m.project_id=p.id
         WHERE p.id=$1 AND m.login=$2 AND m.role='admin' FOR UPDATE OF p FOR SHARE OF m",
    )
    .bind(pid)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    let ended = crate::decisions::Published::Accepted;
    let (mut accepted, mut skipped) = (Vec::new(), Vec::new());
    for id in ids {
        let mut item = tx.begin().await?;
        match publish(&mut item, pid, id, &login, ended).await {
            Ok(()) => {
                item.commit().await?;
                accepted.push(id);
            }
            Err(ApiError(StatusCode::CONFLICT, error)) => {
                item.rollback().await?;
                skipped.push(json!({"id":id,"error":error}));
            }
            Err(e) => return Err(e),
        }
    }
    tx.commit().await?;
    if !accepted.is_empty() {
        app.changed();
    }
    Ok(Json(
        json!({"ok":true,"accepted":accepted,"skipped":skipped}),
    ))
}

#[derive(Deserialize)]
pub struct Prefs {
    profile: Option<String>,
    style: Option<String>,
    theme: Option<String>,
    // `history_kib` from an older client is ignored: the budget is fixed.
    converter_profile: Option<String>,
    converter_style: Option<String>,
    // `converter_direct` is gone: Markdown always opens in MD Converter. An
    // older client still sends it; serde ignores it with any unknown field,
    // and the stored column is no longer read.
}
pub async fn preferences(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Json(p): Json<Prefs>,
) -> Api {
    const CONVERTER_STYLES: &[&str] = &[
        "editorial",
        "bauhaus",
        "terminal",
        "atelier",
        "dossier",
        "risograph",
        "almanac",
        "neongrid",
        "manuscript",
        "expose",
        "drafting",
        "canopy",
        "sorbet",
        "riviera",
    ];
    if !matches!(
        p.profile.as_deref(),
        None | Some("Default" | "Compact" | "Reading")
    ) || !matches!(p.style.as_deref(), None | Some("Dark" | "Light" | "Sepia"))
    {
        return Err(bad("Unknown Markdown preview profile or style."));
    }
    if !matches!(p.converter_profile.as_deref(), None | Some("doc" | "deck"))
        || p.converter_style
            .as_deref()
            .is_some_and(|style| !CONVERTER_STYLES.contains(&style))
    {
        return Err(bad("Unknown MD Converter profile or style."));
    }
    if let Some(theme) = &p.theme
        && !matches!(theme.as_str(), "Light" | "Dark" | "System")
    {
        return Err(bad("Unknown theme."));
    }
    sqlx::query("UPDATE operators SET profile=coalesce($2,profile),style=coalesce($3,style),
        theme=coalesce($4,theme),
        converter_profile=coalesce($5,converter_profile),converter_style=coalesce($6,converter_style)
        WHERE login=$1")
        .bind(&login)
        .bind(p.profile)
        .bind(p.style)
        .bind(p.theme)
        .bind(p.converter_profile)
        .bind(p.converter_style)
        .execute(&app.db)
        .await?;
    app.private_changed(&login);
    ok()
}

#[derive(Deserialize)]
pub struct Cursor {
    before: Uuid,
}

pub async fn older(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(cid): Path<Uuid>,
    Query(cursor): Query<Cursor>,
) -> Api {
    let pid = sqlx::query_scalar::<_, Uuid>(
        "SELECT c.project_id FROM conversations c JOIN members m ON m.project_id=c.project_id
        WHERE c.id=$1 AND c.owner_login=$2 AND m.login=$2",
    )
    .bind(cid)
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    let turns = turns(
        &app.db,
        Some(cid),
        Some(pid),
        &login,
        None,
        Some(cursor.before),
        None,
    )
    .await?;
    Ok(Json(json!(turns)))
}

#[cfg(test)]
mod batch_tests {
    use super::*;

    /// A proposal may carry a switch the launch form does not list only when
    /// the launch request has an on/off field by that name.
    #[test]
    fn a_launch_switch_is_a_boolean_field_of_the_request() {
        for key in ["live_drive", "merge_approved", "yolo"] {
            assert!(Turn::has_switch(key), "{key}");
        }
        for key in [
            "setup",
            "wake_on_jobs",
            "prompt",
            "max_units",
            "repairs",
            "proposal",
            "turbo",
            "",
        ] {
            assert!(!Turn::has_switch(key), "{key}");
        }
    }

    /// A page from before alpha.15 leaves the field out for an unticked box.
    #[test]
    fn a_missing_merge_wish_is_not_the_projects_default() {
        let wish = |body: Value| {
            let turn = serde_json::from_value::<Turn>(body).unwrap();
            let sent = serde_json::to_value(&turn).unwrap();
            (turn.merge_approved, sent.get("merge_approved").cloned())
        };
        let turn = |merge: Value| json!({"prompt":"","kind":"sprint","merge_approved":merge});
        assert_eq!(wish(json!({"prompt":"","kind":"sprint"})), (None, None));
        assert_eq!(wish(turn(json!(null))), (Some(None), Some(json!(null))));
        assert_eq!(
            wish(turn(json!(false))),
            (Some(Some(false)), Some(json!(false)))
        );
    }

    #[test]
    fn batch_size_is_one_to_five_hundred() {
        assert!(batch_ids(vec![]).is_err());
        assert_eq!(
            batch_ids((0..500).map(|_| Uuid::new_v4()).collect())
                .ok()
                .map(|ids| ids.len()),
            Some(500)
        );
        assert!(batch_ids((0..501).map(|_| Uuid::new_v4()).collect()).is_err());
    }

    #[test]
    fn repeated_ids_count_once_and_keep_order() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_eq!(batch_ids(vec![b, a, b, a]).ok(), Some(vec![b, a]));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(serde_json::from_str::<Batch>(r#"{"ids":[],"all":true}"#).is_err());
        assert!(serde_json::from_str::<Batch>(r#"{"ids":["nope"]}"#).is_err());
    }
}
