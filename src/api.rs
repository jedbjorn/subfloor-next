pub(crate) mod board;
pub(crate) mod defaults;
pub(crate) mod merge;
pub(crate) mod repository;
mod sprint;

use crate::{
    Api, ApiError, App,
    auth::{LOCAL, Operator},
    bad,
    changes::{About, What},
    conflict, denied,
};
use axum::{
    Json,
    extract::{Extension, Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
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
        Err(bad("Fill in the text before saving."))
    } else {
        Ok(s)
    }
}

/// Match the browser's Unicode lowercasing even on a cluster initialized
/// with the C locale. Older PostgreSQL installations may use ICU or libc.
pub(crate) async fn search_collation(db: &sqlx::PgPool, searching: bool) -> sqlx::Result<String> {
    if !searching {
        return Ok("pg_catalog.\"default\"".into());
    }
    sqlx::query_scalar(
        "SELECT CASE
           WHEN to_regcollation('pg_catalog.pg_unicode_fast') IS NOT NULL THEN 'pg_catalog.pg_unicode_fast'
           WHEN to_regcollation('pg_catalog.\"und-x-icu\"') IS NOT NULL THEN 'pg_catalog.\"und-x-icu\"'
           WHEN to_regcollation('pg_catalog.\"C.utf8\"') IS NOT NULL THEN 'pg_catalog.\"C.utf8\"'
           WHEN to_regcollation('pg_catalog.\"C.UTF-8\"') IS NOT NULL THEN 'pg_catalog.\"C.UTF-8\"'
           ELSE 'pg_catalog.\"default\"' END",
    )
    .fetch_one(db)
    .await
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
        SELECT jsonb_build_object(
            'running',(SELECT count(*) FROM check_in WHERE owner_login=$1 AND status IN ('queued','running'))
                +(SELECT count(*) FROM background_jobs j JOIN members m ON m.project_id=j.project_id AND m.login=j.owner_login
                    WHERE j.owner_login=$1 AND j.state IN ('queued','running'))
                +(SELECT count(*) FROM acceptance_checks a JOIN members m ON m.project_id=a.project_id
                    AND m.login=a.login WHERE a.login=$1 AND a.status IN ('queued','running')),
            'action_needed',(SELECT count(*) FROM waiting WHERE login=$1 AND level IN ('you','stop')))")
        .bind(login).fetch_one(&app.db).await?;
    Ok(Json(result))
}

// Personal project badges: what waits there (`waiting`), then what runs.
// The drawer and its notification dot request these summaries, throttled and
// independently of state polling.
pub async fn project_badges(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    let result = sqlx::query_scalar::<_, Value>(
        "WITH signals AS (
            SELECT project_id,3 AS priority FROM waiting WHERE login=$1 AND level IN ('you','stop')
            UNION ALL
            SELECT project_id,2 FROM check_in WHERE owner_login=$1 AND status IN ('queued','running')
            UNION ALL
            SELECT j.project_id,CASE WHEN j.state='succeeded' THEN 1 ELSE 2 END
            FROM background_jobs j JOIN members m ON m.project_id=j.project_id AND m.login=j.owner_login
            WHERE j.owner_login=$1 AND (j.state IN ('queued','running')
                OR (j.state='succeeded' AND j.finished_at>now()-interval '24 hours'))
            UNION ALL
            SELECT a.project_id,CASE WHEN a.status='passed' THEN 1 ELSE 2 END
            FROM acceptance_checks a
            JOIN members m ON m.project_id=a.project_id AND m.login=a.login
            WHERE a.login=$1 AND (a.status IN ('queued','running')
                OR (a.status='passed' AND NOT a.cancel_requested AND a.finished_at>now()-interval '24 hours'))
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
    request_id: Option<Uuid>,
    /// Parts of the active view. Without this selector, keep the full API.
    parts: Option<String>,
    plan: Option<String>,
    /// What the events said (`changes`), to read only that: subjects, chats
    /// and projects, each separated by commas. Left out: everything.
    about: Option<String>,
    chats: Option<String>,
    projects: Option<String>,
}

/// The parts of `/state` a reader gets. What belongs to none is in every
/// answer.
struct Parts {
    settings: bool,
    decisions: bool,
    entry_activity: bool,
    list_receipts: bool,
    release: bool,
    work: bool,
    turns: bool,
    board: bool,
    team: bool,
    dispatch: bool,
    counts: bool,
    /// Only these chats, and the rows of these projects.
    chats: Option<Vec<Uuid>>,
    projects: Option<Vec<Uuid>>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StatePart {
    Settings,
    Decisions,
    EntryActivity,
    Release,
    Work,
    Turns,
    Board,
    Team,
    Dispatch,
}

impl Parts {
    fn of(sel: &Selection) -> Api<Self> {
        use StatePart::*;
        let scope = sel
            .parts
            .as_ref()
            .map(|parts| {
                parts
                    .split(',')
                    .filter(|part| !part.is_empty())
                    .map(|part| serde_json::from_value::<StatePart>(json!(part)))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| bad("Unknown state part."))
            })
            .transpose()?;
        let has = |part| scope.as_ref().is_none_or(|parts| parts.contains(&part));
        let Some(about) = &sel.about else {
            return Ok(Self {
                settings: has(Settings),
                decisions: has(Decisions),
                entry_activity: has(EntryActivity),
                list_receipts: has(Decisions),
                release: has(Release),
                work: has(Work),
                turns: has(Turns),
                board: has(Board),
                team: has(Team) || has(Board) || has(Work),
                dispatch: scope.is_some() && has(Dispatch),
                counts: sel.parts.is_some(),
                chats: None,
                projects: None,
            });
        };
        let about = about
            .split(',')
            .map(|word| serde_json::from_value::<About>(json!(word)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| bad("Unknown subject."))?;
        let ids = |list: &Option<String>| {
            let Some(list) = list else { return Ok(None) };
            list.split(',')
                .filter(|id| !id.is_empty())
                .map(|id| id.parse())
                .collect::<Result<Vec<Uuid>, _>>()
                .map(Some)
                .map_err(|_| bad("Unknown chat or project."))
        };
        let any = |of: &[About]| about.iter().any(|a| of.contains(a));
        let work = any(&[About::Work, About::Queue, About::Github, About::Research]);
        Ok(Self {
            settings: has(Settings) && any(&[About::Settings, About::Server, About::Machines]),
            decisions: has(Decisions) && any(&[About::Decisions]),
            entry_activity: has(EntryActivity)
                && (any(&[About::Decisions]) || sel.parts.is_some() && work),
            list_receipts: has(Decisions),
            release: has(Release) && any(&[About::Releases, About::Github]),
            work: has(Work) && work,
            turns: has(Turns) && work,
            board: has(Board) && work,
            team: (has(Team) || has(Board) || has(Work)) && work,
            dispatch: scope.is_some() && has(Dispatch) && work,
            counts: sel.parts.is_some() && work,
            // Only with the open chat does a list of chats say enough.
            chats: ids(&sel.chats)?.filter(|_| sel.conversation.is_some()),
            projects: ids(&sel.projects)?,
        })
    }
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
    let parts = Parts::of(&sel)?;
    // The open project is always there.
    let wanted = parts.projects.clone().map(|mut ids| {
        ids.extend(sel.project);
        ids
    });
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
        WHERE m.login=$1 AND ($2::uuid[] IS NULL OR p.id=ANY($2)) ORDER BY p.created_at",
        crate::github::found::ROW
    ))
    .bind(&login)
    .bind(wanted)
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
            // A pending submission can name its chat before the POST
            // response reaches the browser, including from another view.
            let accepted = if let Some(request) = sel.request_id {
                sqlx::query_scalar(
                    "SELECT r.conversation_id FROM run_requests q
                     JOIN runs r ON r.id=q.run_id JOIN conversations c ON c.id=r.conversation_id
                     JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
                     WHERE q.project_id=$1 AND q.login=$2 AND q.request_id=$3
                       AND c.project_id=$1 AND c.owner_login=$2",
                )
                .bind(pid)
                .bind(&login)
                .bind(request)
                .fetch_optional(db)
                .await?
            } else {
                None
            };
            (pid, accepted, None)
        };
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
    let mut state = serde_json::Map::new();
    let mut cid = add_work(
        &app, &login, pid, selected, target, shared, &parts, &mut state,
    )
    .await?;
    if parts.dispatch
        && parts.chats.as_ref().is_none_or(|ids| cid.is_some_and(|id| ids.contains(&id)))
    {
        let last = sqlx::query_as::<_, (Uuid, Value)>(
            "SELECT c.id,jsonb_build_object('title',c.title,'context_stats',r.context_stats,
                 'cached_input_tokens',u.cached_input_tokens,'has_units',CASE
                     WHEN jsonb_typeof(r.delivery->'units')='array' THEN jsonb_array_length(r.delivery->'units')>0
                     ELSE false END)
             FROM conversations c JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             JOIN LATERAL (SELECT id,context_stats,delivery FROM runs
                 WHERE conversation_id=c.id ORDER BY created_at DESC,id DESC LIMIT 1) r ON true
             LEFT JOIN model_usage u ON u.run_id=r.id AND u.step='lead'
             WHERE c.project_id=$1 AND c.owner_login=$2 AND c.role<>'OPS'
                 AND (c.id=$3 OR $3 IS NULL AND agent_history_chat(c))
             ORDER BY c.updated_at DESC,c.id DESC LIMIT 1",
        )
        .bind(pid)
        .bind(&login)
        .bind(cid)
        .fetch_optional(db)
        .await?;
        if let Some((id, summary)) = last {
            cid = Some(id);
            add(&mut state, json!({"chat_dispatch": summary}));
        } else {
            add(&mut state, json!({"chat_dispatch": null}));
        }
    }
    if parts.decisions {
        let entries = if sel.parts.is_some() {
            crate::decisions::store::summaries(&app, &login, pid, &Default::default()).await?
        } else {
            json!({
                "personal_preferences": crate::decisions::store::preferences(db, &login, pid).await?,
                "decisions": crate::decisions::store::decisions(&app, &login, pid).await?,
            })
        };
        add(&mut state, entries);
    }
    if parts.entry_activity {
        let entries = if sel.parts.is_none() || parts.list_receipts {
            crate::decisions::store::receipts(db, &login, pid).await?
        } else if let Some(chat) = cid {
            crate::decisions::store::receipts_in_chat(db, &login, pid, Some(chat)).await?
        } else {
            Vec::new()
        };
        add(
            &mut state,
            json!({
                "entry_receipts": entries,
                "decision_clean_up": crate::decisions::store::fullest(db, &login, pid).await?,
            }),
        );
    }
    if parts.release {
        let release = match pid {
            Some(id) => crate::releases::current(&app, id, &login).await?,
            None => None,
        };
        add(&mut state, json!({"release": release}));
    }
    if parts.settings {
        add(&mut state, settings(&app, &login, pid).await?);
    }
    if let Some(plan) = &sel.plan {
        let marks = crate::planning::marks(db, pid, &login, plan).await?;
        add(&mut state, json!({"plan_marks": marks}));
    }
    let (now, questions, mark, retained) = sqlx::query_as::<_, (i64, i64, String, Vec<Uuid>)>(
        "SELECT run_ms(clock_timestamp()),(SELECT count(*) FROM waiting_you WHERE login=$1),
             -- Changes with any of their questions, so a client reads those only then.
             concat((SELECT max(changed_at) FROM questions WHERE owner_login=$1),' ',
                 (SELECT count(*) FROM question_answers WHERE owner_login=$1 AND delivered_at IS NULL)),
             -- Invalidate previews in older pages already loaded by this reader.
             ARRAY(SELECT f.id FROM chat_files f JOIN members m ON m.project_id=f.project_id AND m.login=f.owner_login
                   WHERE f.conversation_id=$2 AND f.owner_login=$1 AND f.deleted_at IS NULL)",
    )
    .bind(&login)
    .bind(if sel.parts.is_none() || parts.turns || target.is_some() { cid } else { None })
    .fetch_one(db)
    .await?;
    add(
        &mut state,
        json!({"build":crate::server_update::running(),"projects":projects,"project_id":pid,
        "user":if login==LOCAL{app.access().owner}else{login.clone()},"is_owner":login==LOCAL,"can_maintain":login==LOCAL && local,
        "role_defaults":crate::models::defaults::shown(&app, &login),
        "server_ms":now,"questions":questions,"questions_mark":mark}),
    );
    // Without them nobody asked for a chat.
    if parts.work || cid.is_some() {
        add(&mut state, json!({"conversation_id": cid}));
        if sel.parts.is_none() || parts.turns || target.is_some() {
            add(&mut state, json!({"retained_files": retained}));
        }
    }
    if parts.counts {
        let live_board: i64 = sqlx::query_scalar(
            "WITH live AS (
                SELECT coalesce(work_of(job_parent),id) AS id FROM runs
                WHERE (status IN ('queued','running') OR job_wake='pending' OR input_open)
                  AND (status IN ('queued','running') OR job_wake='pending')
                UNION
                SELECT source_run FROM background_jobs
                WHERE project_id=$1 AND owner_login=$2 AND state IN ('queued','running')
             )
             SELECT count(*) FROM live JOIN runs r USING(id) JOIN conversations c ON c.id=r.conversation_id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             WHERE c.project_id=$1 AND c.owner_login=$2 AND r.sprint_run IS NULL
               AND r.kind IN ('sprint','build') AND r.job_parent IS NULL",
        )
        .bind(pid)
        .bind(&login)
        .fetch_one(db)
        .await?;
        add(&mut state, json!({"live_board": live_board}));
    }
    Ok(Json(Value::Object(state)))
}

fn add(state: &mut serde_json::Map<String, Value>, part: Value) {
    if let Value::Object(part) = part {
        state.extend(part);
    }
}

/// The chats, the open one's turns and the board, and what hangs on them.
/// With `chats` only their rows, and the turns only if the open one is among
/// them. Returns the open chat.
#[allow(clippy::too_many_arguments)]
async fn add_work(
    app: &App,
    login: &str,
    pid: Option<Uuid>,
    selected: Option<Uuid>,
    target: Option<Uuid>,
    shared: bool,
    parts: &Parts,
    state: &mut serde_json::Map<String, Value>,
) -> Api<Option<Uuid>> {
    let db = &app.db;
    let only = parts.chats.as_deref();
    if parts.team {
        let team_work = match pid {
            Some(id) if shared => crate::teammates::work(app, id, login).await?,
            _ => Vec::new(),
        };
        add(state, json!({"team_work": team_work}));
    }
    // Someone else's work.
    if only.is_some_and(|ids| ids.is_empty()) {
        return Ok(selected);
    }
    let mut cid = selected;
    if parts.work {
        let (open, threads, agent_work) = chat_index(app, login, pid, selected, only, None).await?;
        cid = open;
        add(
            state,
            json!({
                "conversations": threads,
                "agent_history": crate::team::histories(db, pid, login).await?,
                "agent_work": agent_work,
            }),
        );
    }
    if (parts.turns || target.is_some())
        && only.is_none_or(|ids| cid.is_some_and(|cid| ids.contains(&cid)))
    {
        let runs = if parts.turns {
            turns(db, cid, pid, login, None, None, None, None).await?
        } else {
            Vec::new()
        };
        // Keep an isolated historical turn out of the contiguous paging window.
        let linked_run = if let Some(id) = target
            && !runs.iter().any(|r| r["id"] == id.to_string())
        {
            Some(
                turns(db, cid, pid, login, None, None, Some(id), None)
                    .await?
                    .pop()
                    .ok_or_else(unavailable_link)?,
            )
        } else {
            None
        };
        add(state, json!({"runs": runs, "linked_run": linked_run}));
    }
    if parts.board {
        add(
            state,
            json!({
                "sprints": turns(db, cid, pid, login, Some("sprint"), None, None, only).await?,
                "mini_sprints": turns(db, cid, pid, login, Some("build"), None, None, only).await?,
            }),
        );
    }
    Ok(cid)
}

/// What a person chose and set up. It rarely changes.
async fn settings(app: &App, login: &str, pid: Option<Uuid>) -> Api<Value> {
    let db = &app.db;
    let delivery_defaults = match pid {
        Some(id) => Some(defaults::current(db, id, login).await?),
        None => None,
    };
    let global_presets = sqlx::query_scalar::<_, Value>(
        "SELECT to_jsonb(g)-'login'||'{\"source\":\"global\"}'::jsonb FROM global_presets g
         WHERE login=$1 ORDER BY role,workload",
    )
    .bind(login)
    .fetch_all(db)
    .await?;
    let prefs = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('profile',profile,'style',style,'theme',theme,
           'converter_profile',converter_profile,'converter_style',converter_style)
         FROM operators WHERE login=$1",
    )
    .bind(login)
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
    .bind(login)
    .fetch_all(db)
    .await?;
    let update_result = if login == LOCAL {
        crate::server_update::result(app).await?
    } else {
        None
    };
    Ok(json!({
        "invitations": crate::sharing::inbox(app, login).await?,
        "update_result": update_result,
        "reserve": crate::limits::Limits::read(db).await?.reserve,
        "model": app.cfg.model.as_deref().unwrap_or("Codex default"),
        "effort": app.cfg.effort.as_deref().unwrap_or("default"),
        "commands_default": crate::commands::server_default(db).await?,
        "server_defaults": crate::server_defaults::shown(db).await?,
        "preferences": prefs,
        "presets": presets,
        "delivery_defaults": delivery_defaults,
        "opencode": crate::connections::opencode(app, login).await,
        "global_presets": global_presets,
        "global_delivery": defaults::global(db, login).await?,
    }))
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
        chat_index(&app, &login, Some(id), None, None, Some(page))
            .await?
            .1
    )))
}

async fn chat_index(
    app: &App,
    login: &str,
    pid: Option<Uuid>,
    selected: Option<Uuid>,
    only: Option<&[Uuid]>,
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
         AND agent_history_chat(conversations) AND ($4::uuid[] IS NULL OR id=ANY($4)) ORDER BY updated_at DESC LIMIT (CASE WHEN $3::uuid IS NULL THEN 500 ELSE 499 END))
        UNION ALL
        SELECT * FROM conversations WHERE owner_login=$1 AND project_id=$2 AND role<>'OPS' AND id=$3 AND ($4 IS NULL OR id=ANY($4)))"
    };
    let sql = with.to_owned()+"
        SELECT c.id,(to_jsonb(c)-'owner_login'-'auto_close')||CASE WHEN h.conversation_id IS NOT NULL THEN jsonb_build_object('current',true) ELSE '{}'::jsonb END||jsonb_strip_nulls(to_jsonb(last_turn))||jsonb_strip_nulls(to_jsonb(added)) FROM threads c
        JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
        LEFT JOIN current_chats h ON h.conversation_id=c.id AND h.project_id=c.project_id
            AND h.login=c.owner_login AND h.role=c.role AND h.lane=c.lane
        JOIN LATERAL (SELECT status,coalesce(asked_as,kind) AS kind,w.work_ref,w.feature_ref,setup,people.subagents,CASE WHEN status='running' THEN id END AS running_id,paused,resume_ms,
            CASE WHEN NOT question_set_aside THEN question END AS question,
            CASE WHEN question_set_aside THEN true END AS set_aside,
            CASE WHEN input_open THEN (SELECT q.id FROM pending_questions q WHERE q.run_id=r.id) END AS live_question_id,
            (SELECT nullif(count(*),0) FROM questions q WHERE q.conversation_id=c.id AND q.status='open') AS open_questions,
            CASE WHEN input_open AND live_message<>'' THEN left(live_message,240)
                 WHEN status IN ('queued','running','blocked','failed','cancelled') THEN left(work_progress(kind,status,progress,c.project_id),240)
                 WHEN length(answer)>480 THEN left(answer,240)||E'\n…\n'||right(answer,240)
                 ELSE answer END AS preview
            FROM (SELECT id,job_parent,live_drive,status,kind,(setup_grant IS NOT NULL AND (setup_taken OR coalesce((context_stats->>'receipt')::int,0)>0)) AS setup,
                         question_set_aside,question,input_open,live_message,progress,answer,
                         CASE WHEN status='blocked' AND delivery IS NULL
                              AND (resume_at IS NOT NULL OR limited->>'choice'='close') THEN true END AS paused,
                         CASE WHEN status='blocked' THEN run_ms(resume_at) END AS resume_ms
                  FROM runs WHERE conversation_id=c.id ORDER BY created_at DESC,id DESC LIMIT 1) r
            -- After a release's live drive the chat keeps the work of the turn before.
            LEFT JOIN LATERAL (
                SELECT coalesce(work_of(job_parent),id) AS work,kind AS asked_as FROM runs
                WHERE r.live_drive IS NOT NULL AND conversation_id=c.id AND live_drive IS NULL
                ORDER BY created_at DESC,id DESC LIMIT 1
            ) before ON true
            LEFT JOIN LATERAL (
                SELECT * FROM work_references WHERE run_id=coalesce(before.work,work_of(r.job_parent),r.id) LIMIT 1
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
        query.bind(selected).bind(only).fetch_all(&app.db).await?
    };
    if only.is_none()
        && let Some(cid) = selected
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

#[allow(clippy::too_many_arguments)]
async fn turns(
    db: &sqlx::PgPool,
    cid: Option<Uuid>,
    pid: Option<Uuid>,
    login: &str,
    board: Option<&str>,
    before: Option<Uuid>,
    target: Option<Uuid>,
    only: Option<&[Uuid]>,
) -> Api<Vec<Value>> {
    Ok(sqlx::query_scalar::<_, Value>(include_str!("turns.sql"))
        .bind(cid)
        .bind(pid)
        .bind(login)
        .bind(board)
        .bind(before)
        .bind(target)
        .bind(only)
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
            return Err(bad("Saved check is too long or invalid."));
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
    let (rev, target) = sqlx::query_as::<_, (i64, Uuid)>(
        "SELECT p.environment_revision,p.machine_id FROM projects p JOIN members m ON m.project_id=p.id
        WHERE p.id=$1 AND m.login=$2 AND m.role='admin' FOR UPDATE OF p, m",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    // The last save wins, but a form that showed another dev target does not
    // bring it back, nor give its check to this one.
    if p.target_id.is_some_and(|id| id != target)
        && p.environment_revision
            .is_some_and(|expected| expected != rev)
    {
        return Err(conflict(
            "The dev target changed. Check the current target in Admin before editing.",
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
    app.changed_in(What::project(id));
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
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_scope: Option<Value>,
    feature_id: Option<Uuid>,
    /// The New chat card this chat begins with (src/starters.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    starter: Option<String>,
    /// Added to this message (src/files.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    files: Vec<Uuid>,
    /// How to tell that it works. The assignment shows it below its scope.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    criteria: String,
    /// One saved spec to build, not the list of specs supplied as context.
    #[serde(skip_serializing_if = "Option::is_none")]
    spec: Option<i32>,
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
    /// Another role's message started this turn. Only the host says so.
    #[serde(skip)]
    message: Option<Uuid>,
}

/// Tells a field that is null from one that is left out.
fn present<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<Option<bool>>, D::Error> {
    Option::deserialize(value).map(Some)
}

/// What a mini-sprint starts with.
pub(crate) struct Mini {
    /// The turn whose reply started it: it starts one.
    pub from: Uuid,
    pub spec: Option<i32>,
    pub prompt: String,
    pub criteria: String,
    pub dev: crate::models::Selection,
    pub reviewer: crate::models::Selection,
    /// PLN's own mini-sprint: its spec is frozen with the work.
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
    crate::models::prepare_default(
        &app,
        id,
        &login,
        t.conversation_id,
        t.role.as_deref(),
        t.selection.as_ref(),
    )
    .await?;
    for (role, selection) in [("REV", &t.reviewer), ("PLN", &t.planner)] {
        if let Some(selection) = selection {
            crate::models::prepare_default(&app, id, &login, None, Some(role), Some(selection))
                .await?;
        }
    }
    let mut tx = app.db.begin().await?;
    let sent = with_criteria(&t.prompt, &t.criteria);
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
    // A new turn can change the positions of this operator's queued work.
    app.changed_in(What::project(id).on(About::Queue));
    Ok(receipt)
}

/// An assignment as everyone reads it: how to tell that it works comes last.
pub(crate) fn with_criteria(scope: &str, criteria: &str) -> String {
    match criteria.trim() {
        "" => scope.to_owned(),
        criteria => format!("{}\n\nAcceptance criteria\n{criteria}", scope.trim()),
    }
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

    /// The same turn for another role's message, in the seat it names.
    pub(crate) fn for_message(mut self, message: Uuid, seat: Option<i32>) -> Self {
        (self.message, self.lane) = (Some(message), seat);
        self
    }

    /// A mini-sprint in a DEV chat of its own.
    pub(crate) fn mini_sprint(mini: Mini) -> Self {
        Self {
            request_id: Some(mini.from),
            proposal: Some(mini.from),
            spec: mini.spec,
            criteria: mini.criteria,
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
            criteria: String::new(),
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
            expected_scope: None,
            feature_id: None,
            starter: None,
            files: Vec::new(),
            spec: None,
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
            message: None,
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
    let scope_only = t.prompt.trim().to_owned();
    t.prompt = with_criteria(&t.prompt, &t.criteria);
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
            "New Builds and Sprints are paused for maintenance or a setup test on this dev box. Use Ask or contact your project admin.",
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
        let silent = silent.or(start.and_then(|s| match unspoken {
            true => Some(s.title.to_owned()),
            // The command a card sent goes by the card's name.
            false => (prompt.strip_prefix('$')?.strip_prefix(s.key)?.strip_prefix(' '))
                .map(|rest| format!("{} · {rest}", s.title)),
        }));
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
            // The card is the chat's own, not of a release's live drive in it.
            "SELECT (SELECT feature_id FROM runs WHERE conversation_id=$1 AND live_drive IS NULL
                 ORDER BY created_at DESC,id DESC LIMIT 1),id,status IN ('running','queued') FROM runs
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
            && t.expected_scope.is_none()
        {
            return Err(bad("Review the linked feature before launching."));
        }
        if let Some(expected) = &t.expected_scope {
            crate::planning::check_scope(tx, id, feature, expected).await?;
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
            return Err(bad("Set up a saved check before launching independent review."));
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
    // operation. It takes the person's own message with a retry key, or a
    // role's message to ADM: never a follow-up the host queued.
    let setup_grant = admin_grant.filter(|_| {
        role == "ADM"
            && t.kind == "ask"
            && (t.message.is_some() || t.request_id.is_some_and(|key| !key.is_nil()))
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
        (conversation_id,prompt,kind,dev,verify,feature_id,feature_context,machine_id,environment_revision,packs,pack_versions,revit_year,delivery,id,session_decisions,named_checks,setup_grant,sprint_run,sprint_item,unspoken,job_follow_up,planner_lane,temporary_mini,mini_return,build_specs,criteria,role_message)
        SELECT $1,$2,$3,$4,$5,$6,$7,p.machine_id,p.environment_revision,e.packs,e.pack_versions,e.revit_year,$9,$10,$11,
               CASE WHEN $3='ask' THEN '[]'::jsonb ELSE e.named_checks END,$12,$13,$14,$15,$16,$17,$18,$19,
               CASE WHEN $3<>'ask' AND $13::uuid IS NULL THEN launch_specs(p.id,$6,$22,$20,$21,$3='sprint') END,nullif(btrim($23),''),$24
        FROM projects p JOIN project_environments e ON e.project_id=p.id AND e.machine_id=p.machine_id
        WHERE p.id=$8 RETURNING id")
        .bind(cid).bind(prompt).bind(&t.kind).bind(dev).bind(verify).bind(feature_id).bind(&scope).bind(id).bind(&delivery).bind(rid).bind(decisions).bind(setup_grant).bind(sprint).bind(item).bind(unspoken).bind(job_follow_up).bind(t.planner_lane).bind(t.mini).bind(t.mini_return)
        .bind(t.spec).bind(t.proposal.or(t.plan_reply)).bind(scope_only).bind(&t.criteria).bind(t.message)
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
               AND (resume_at IS NOT NULL OR runs.conducted)))
          AND (EXISTS(SELECT FROM members m WHERE m.project_id=c.project_id AND m.login=c.owner_login)
               OR (c.project_id IS NULL AND c.role='OPS' AND c.owner_login=$3))
        RETURNING runs.conversation_id")
        .bind(login).bind(id).bind(LOCAL).fetch_optional(&app.db).await?;
    let Some(conversation) = changed else {
        return Err(conflict("No active run to cancel."));
    };
    let mut tx = app.db.begin().await?;
    for kind in [
        &crate::standstill::HOST_FAILURE,
        &crate::standstill::MERGING,
        &crate::standstill::CHAT,
    ] {
        crate::standstill::close(&mut tx, id, kind).await?;
    }
    tx.commit().await?;
    crate::scheduler::interrupt(id);
    crate::conductor::parallel::stop_units(app, id).await?;
    // Research the conversation started keeps running after a turn ends,
    // but not after the operator cancels it.
    crate::research::stop_conversation(app, login, conversation).await?;
    // Other work on its feature, in any chat, may have waited for it.
    app.changed_in(What::around(id).on(About::Queue));
    Ok(())
}

/// The operator's machine command receipts for one project turn.
pub async fn machine_commands(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
) -> Api {
    let records = sqlx::query_scalar::<_, Value>(
        "SELECT coalesce((SELECT jsonb_agg(to_jsonb(k) ORDER BY k.id) FROM (
             SELECT k.id,k.machine,k.command,k.state,k.exit_code,k.started_at,k.finished_at
             FROM machine_commands k WHERE k.run_id=r.id AND k.login=c.owner_login
             ORDER BY k.id DESC LIMIT 200
         ) k),'[]'::jsonb)
         FROM runs r JOIN conversations c ON r.conversation_id=c.id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2",
    )
    .bind(id)
    .bind(login)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(crate::missing)?;
    Ok(Json(json!({"commands": records})))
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

/// A decision written directly: the member's own, in force at once.
pub async fn decide(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(d): Json<Decision>,
) -> Api {
    let mut tx = app.db.begin().await?;
    let id = crate::decisions::store::write(&mut tx, pid, &login, &d.body, d.supersedes).await?;
    let receipt = sqlx::query_scalar(
        "SELECT jsonb_build_object('ok',true,'id',d.id,'number',n.number,'title',decision_title(d.body))
         FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id WHERE d.id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    app.changed_in(What::project(pid).on(About::Decisions));
    Ok(Json(receipt))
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
    app.private_changed_in(&login, What::about(About::Settings));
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
        None,
    )
    .await?;
    Ok(Json(json!(turns)))
}

#[cfg(test)]
mod batch_tests {
    use super::*;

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
}

#[cfg(test)]
mod state_tests {
    use super::*;
    use crate::{Config, connections::Access, test_db::Cluster};
    use clap::Parser;
    use std::sync::Arc;

    /// A turn paused at a limit sends when it goes on, for the chat list and
    /// Check in. A reader that heard what changed gets those parts alone, and
    /// they are the same as in the whole.
    #[tokio::test]
    async fn a_paused_turn_says_until_when_and_state_is_read_in_parts() -> anyhow::Result<()> {
        let Some(cluster) = Cluster::start() else {
            eprintln!("test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let state = tempfile::tempdir()?;
        let app = App {
            cfg: Arc::new(Config::parse_from([
                "subfloord",
                "--state",
                state.path().to_str().unwrap(),
            ])),
            db: cluster.pool("postgres").await,
            events: tokio::sync::broadcast::channel(4).0,
            input: Arc::default(),
            permissions: tokio::sync::watch::channel(()).0,
            markdown: Arc::default(),
            access: Arc::new(std::sync::RwLock::new(Access {
                owner: LOCAL.into(),
                host: None,
                port: None,
                operators: false,
            })),
            harness: Arc::default(),
        };
        sqlx::migrate!().run(&app.db).await?;
        let project: Uuid = sqlx::query_scalar(
            "WITH o AS (INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING),
                p AS (INSERT INTO projects(path,name,mode,dev,verify) VALUES('/p','p','small','Local','') RETURNING id,machine_id)
             INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM p RETURNING project_id",
        )
        .fetch_one(&app.db)
        .await?;
        sqlx::query("INSERT INTO members(project_id,login,role) VALUES($1,'local','admin') ON CONFLICT DO NOTHING")
            .bind(project)
            .execute(&app.db)
            .await?;
        sqlx::query(
            "WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                VALUES($1,'local','x','DEV') RETURNING id)
             INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
             SELECT id,'build','x','','','running' FROM c",
        )
        .bind(project)
        .execute(&app.db)
        .await?;
        sqlx::query(
            "UPDATE runs SET status='blocked',finished_at=now(),resume_at=to_timestamp(4007196300)",
        )
        .execute(&app.db)
        .await?;
        let chats = chat_index(&app, LOCAL, Some(project), None, None, None)
            .await
            .unwrap()
            .1;
        assert_eq!(chats[0]["resume_ms"], json!(4_007_196_300_000_i64));
        let waiting = crate::checkin::list(State(app.clone()), Extension(Operator(LOCAL.into())))
            .await
            .unwrap()
            .0;
        assert_eq!(waiting["recent"][0]["resume_ms"], chats[0]["resume_ms"]);
        let chat = serde_json::from_value(chats[0]["id"].clone())?;
        let shown = turns(&app.db, Some(chat), Some(project), LOCAL, None, None, None, None)
            .await
            .unwrap();
        assert_eq!(shown[0]["resume_ms"], chats[0]["resume_ms"]);

        let other: Uuid = sqlx::query_scalar(
            "INSERT INTO conversations(project_id,owner_login,title,role)
             VALUES($1,'local','y','DEV') RETURNING id",
        )
        .bind(project)
        .fetch_one(&app.db)
        .await?;
        sqlx::query(
            "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
             VALUES($1,'build','y','','','complete')",
        )
        .bind(other)
        .execute(&app.db)
        .await?;
        let read = async |more: Value| {
            let mut ask = json!({"project": project, "conversation": chat});
            for (key, value) in more.as_object().unwrap() {
                ask[key] = value.clone();
            }
            let state = super::state(
                State(app.clone()),
                Extension(Operator(LOCAL.into())),
                Extension(crate::auth::LocalConnection(true)),
                Query(serde_json::from_value(ask).unwrap()),
            );
            state.await.map(|Json(state)| state)
        };
        let keys = |state: &Value| -> std::collections::BTreeSet<String> {
            state.as_object().unwrap().keys().cloned().collect()
        };
        let whole = read(json!({})).await.unwrap();
        // Every key belongs to a subject or is always there.
        let all = read(json!({"about": "work,decisions,settings,releases"}))
            .await
            .unwrap();
        assert_eq!(keys(&all), keys(&whole));
        let head = read(json!({"about": "records"})).await.unwrap();
        assert!(keys(&head).is_subset(&keys(&whole)) && head.get("conversations").is_none());
        for key in ["user", "project_id", "conversation_id", "projects"] {
            assert_eq!(head[key], whole[key]);
        }
        let settings = read(json!({"parts": "settings"})).await.unwrap();
        assert_eq!(settings["preferences"], whole["preferences"]);
        assert!(settings["live_board"].is_number());
        for key in [
            "runs",
            "conversations",
            "decisions",
            "release",
            "sprints",
            "retained_files",
        ] {
            assert!(settings.get(key).is_none(), "{key}");
        }
        let dispatch = read(json!({"parts": "dispatch"})).await.unwrap();
        assert!(dispatch["chat_dispatch"]["title"].is_string());
        assert!(dispatch.get("runs").is_none());
        let chat_state = read(json!({"parts": "settings,work,turns,board,entry_activity,release"}))
            .await
            .unwrap();
        assert_eq!(chat_state["runs"], whole["runs"]);
        assert!(chat_state.get("decisions").is_none());
        // One chat's rows are the ones in the whole list, and the open chat's
        // turns come only when it is that one.
        let of = |list: &Value, key: &str, chat: Uuid| -> Vec<Value> {
            let rows = list.as_array().unwrap().iter();
            rows.filter(|r| r[key] == json!(chat)).cloned().collect()
        };
        for (id, open) in [(other, false), (chat, true)] {
            let part = read(json!({"about": "work", "chats": id})).await.unwrap();
            assert_eq!(part["conversations"], json!(of(&whole["conversations"], "id", id)));
            assert_eq!(
                part["mini_sprints"],
                json!(of(&whole["mini_sprints"], "conversation_id", id))
            );
            assert_eq!(part["mini_sprints"].as_array().unwrap().len(), 1);
            assert_eq!(part.get("runs").is_some(), open);
        }
        let none = read(json!({"about": "work", "chats": ""})).await.unwrap();
        assert!(none.get("conversations").is_none() && none.get("team_work").is_some());
        assert!(read(json!({"about": "anything"})).await.is_err());
        Ok(())
    }
}
