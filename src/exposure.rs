//! Exposure findings: a secret reached an agent's context. Information for
//! the operator, never a gate: nothing here blocks, pauses or changes a turn.
//!
//! Detection lives in `vault::detect`; this is the store, its access rules
//! and the routes. A finding is one secret per project (server-wide findings
//! have no project): count, first and last seen, the last ten places, and
//! open or handled. A vault value's finding closes by itself once that entry
//! is rotated after the finding was first seen.
//!
//! A place keeps the line the secret stood in, without the secret and
//! anything else in doubt (`detect::Passage`). It follows the place's access
//! rules and goes when the finding is handled or the chat is deleted
//! (migration 0181).
//!
//! Who sees what: a vault value's finding and every server-wide finding go
//! to the owner only (the vault is theirs alone and only they can rotate).
//! A token-shape finding in a project goes to that project's admins, and to
//! a member when it was seen in one of their own chats (they see only those
//! places).
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    changes::{About, What},
    conflict, missing,
    vault::detect::{self, Kind, Passage, Scope, Sighting},
};
use axum::{
    Json, Router,
    extract::{Extension, Path, Query, State},
    routing::{get, post},
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::HashSet;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/exposure", get(list))
        .route("/api/exposure/{id}/handle", post(handle))
        .route("/api/exposure/{id}/reopen", post(reopen))
        .route("/api/exposure/{id}/except", post(except))
        .route("/api/exposure/exceptions", get(exceptions))
        .route("/api/exposure/exceptions/{id}", post(change_exception))
        .route("/api/exposure/exceptions/{id}/matches", get(matches))
}

/// A database error for the server log. Values are never bound to a query,
/// so no error can carry one.
pub(crate) fn short(e: &sqlx::Error) -> String {
    e.to_string().chars().take(200).collect()
}

/// The chat, envelope run, project and chat owner a scope belongs to.
#[derive(Debug, Default, PartialEq)]
struct Place {
    project: Option<Uuid>,
    chat: Option<Uuid>,
    run: Option<Uuid>,
    owner: Option<String>,
}

async fn resolve(db: &PgPool, scope: Scope) -> sqlx::Result<Place> {
    let found = if let Some(run) = scope.run {
        // A reviewed step belongs to its envelope's chat; the mark goes there.
        sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>, Option<String>, Uuid)>(
            "SELECT c.id,c.project_id,c.owner_login,coalesce(r.parent_run,r.id)
             FROM runs r LEFT JOIN runs e ON e.id=r.parent_run
             LEFT JOIN conversations c ON c.id=coalesce(r.conversation_id,e.conversation_id)
             WHERE r.id=$1",
        )
        .bind(run)
        .fetch_optional(db)
        .await?
        .map(|(chat, project, owner, run)| Place {
            project,
            chat,
            run: Some(run),
            owner,
        })
    } else if let Some(chat) = scope.chat {
        sqlx::query_as::<_, (Option<Uuid>, String)>(
            "SELECT project_id,owner_login FROM conversations WHERE id=$1",
        )
        .bind(chat)
        .fetch_optional(db)
        .await?
        .map(|(project, owner)| Place {
            project,
            chat: Some(chat),
            run: None,
            owner: Some(owner),
        })
    } else {
        None
    };
    Ok(found.unwrap_or(Place {
        project: scope.project,
        chat: scope.chat,
        run: scope.run,
        owner: None,
    }))
}

const NIL: &str = "'00000000-0000-0000-0000-000000000000'::uuid";

/// One row per occurrence, even if the same marker appeared twice in one
/// command. No fingerprint, command text, path or title in the log.
pub(crate) async fn log_matches(
    app: &App,
    scope: Scope,
    sighting: &Sighting,
    patterns: &[Value],
) -> sqlx::Result<HashSet<i64>> {
    if patterns.is_empty() {
        return Ok(HashSet::new());
    }
    let place = resolve(&app.db, scope).await?;
    // Prefer a keyed exception. Older sightings with no pattern can only
    // match by rule and fingerprint. Log once even if both rules apply.
    let matched = sqlx::query_scalar(&format!(
        "WITH matched AS (
            SELECT idx,coalesce(e.id,old.id) AS exception_id
            FROM jsonb_to_recordset($1) h(idx bigint,pattern jsonb,rule text,fp text)
            LEFT JOIN exposure_exceptions e ON coalesce(e.project_id,{NIL})=$2 AND e.enabled
                AND e.pattern=exposure_pattern(h.pattern,h.rule,h.fp)
            LEFT JOIN exposure_exceptions old ON coalesce(old.project_id,{NIL})=$2 AND old.enabled
                AND old.pattern=exposure_pattern(NULL,h.rule,h.fp)
         ), logged AS (
            INSERT INTO exposure_matches(exception_id,surface,direction,chat,run,owner_login)
            SELECT exception_id,$3,$4,$5,$6,$7 FROM matched WHERE exception_id IS NOT NULL
         )
         SELECT idx FROM matched WHERE exception_id IS NOT NULL"
    ))
    .bind(sqlx::types::Json(patterns))
    .bind(place.project.unwrap_or_default())
    .bind(sighting.surface)
    .bind(json!(sighting.direction).as_str())
    .bind(place.chat)
    .bind(place.run)
    .bind(place.owner)
    .fetch_all(&app.db)
    .await?;
    Ok(matched.into_iter().collect())
}

/// Record one sighting.
async fn store(
    db: &PgPool,
    place: &Place,
    kind: Kind,
    fingerprint: &str,
    sighting: &Sighting,
) -> sqlx::Result<()> {
    let (rule, entry, previous) = match kind {
        Kind::Shape(rule) => (Some(rule), None, false),
        Kind::Vault { entry, previous } => (None, Some(entry), previous),
    };
    let at = json!({
        "at": crate::attention::now(),
        "pattern": sighting.pattern,
        "surface": sighting.surface,
        "detail": sighting.detail,
        "direction": sighting.direction,
        "chat": place.chat,
        "run": place.run,
        "owner": place.owner,
        "passage": sighting.passage,
    });
    let reopen = "f.status='handled' AND f.handled_by<>'rotation'";
    let sql = format!(
        "INSERT INTO exposure_findings AS f
            (project_id,fingerprint,rule,entry_id,entry_name,entry_owner,sightings,seen_by,status,handled_by,handled_at)
         VALUES ($1,$2,$3,$4,(SELECT name FROM vault_entries WHERE id=$4),
            (SELECT owner_login FROM vault_entries WHERE id=$4),jsonb_build_array($5::jsonb),
            CASE WHEN $6::text IS NULL THEN '{{}}'::text[] ELSE ARRAY[$6::text] END,
            -- A value already rotated out (its grace window) needs no rotation.
            CASE WHEN $7 THEN 'handled' ELSE 'open' END,
            CASE WHEN $7 THEN 'rotation' END, CASE WHEN $7 THEN now() END)
         ON CONFLICT ((coalesce(project_id,{NIL})),fingerprint) DO UPDATE SET
            count=f.count+1, last_seen=now(),
            -- Once the value is in the vault, the finding points at its entry.
            entry_id=coalesce(f.entry_id,EXCLUDED.entry_id),
            rule=CASE WHEN f.entry_id IS NULL AND EXCLUDED.entry_id IS NOT NULL THEN NULL ELSE f.rule END,
            entry_name=coalesce(EXCLUDED.entry_name,f.entry_name),
            entry_owner=coalesce(EXCLUDED.entry_owner,f.entry_owner),
            sightings=(SELECT coalesce(jsonb_agg(e ORDER BY i),'[]') FROM
                jsonb_array_elements(EXCLUDED.sightings||f.sightings) WITH ORDINALITY t(e,i) WHERE i<=10),
            seen_by=CASE WHEN EXCLUDED.seen_by<@f.seen_by THEN f.seen_by ELSE f.seen_by||EXCLUDED.seen_by END,
            -- Seen again after someone marked it handled: it needs a look again.
            status=CASE WHEN {reopen} THEN 'open' ELSE f.status END,
            handled_by=CASE WHEN {reopen} THEN NULL ELSE f.handled_by END,
            handled_at=CASE WHEN {reopen} THEN NULL ELSE f.handled_at END"
    );
    sqlx::query(&sql)
        .bind(place.project)
        .bind(fingerprint)
        .bind(rule)
        .bind(entry)
        .bind(at)
        .bind(&place.owner)
        .bind(previous)
        .execute(db)
        .await?;
    Ok(())
}

/// Record one sighting and tell whoever may see it. Called by the scanner
/// task only (`vault::detect::start`).
pub(crate) async fn record(
    app: &App,
    scope: Scope,
    kind: Kind,
    fingerprint: &str,
    sighting: &Sighting,
) -> sqlx::Result<()> {
    let place = resolve(&app.db, scope).await?;
    store(&app.db, &place, kind, fingerprint, sighting).await?;
    // Badges and Check in read on the next workspace update.
    // `exposure_visible`: a project's admins see token shapes in every chat.
    match place.project {
        Some(project) => app.changed_in(What::project(project).on(About::Attention)),
        None => app.private_changed_in(LOCAL, What::about(About::Attention)),
    }
    // A vault value is its holder's, who may not have heard that.
    if let Kind::Vault { entry, .. } = kind
        && let Some(holder) = sqlx::query_scalar::<_, String>(
            "SELECT v.owner_login FROM vault_entries v WHERE v.id=$1 AND CASE WHEN $2::uuid IS NULL THEN v.owner_login<>$3
                ELSE NOT EXISTS(SELECT FROM members m WHERE m.project_id=$2 AND m.login=v.owner_login) END",
        )
        .bind(entry)
        .bind(place.project)
        .bind(LOCAL)
        .fetch_optional(&app.db)
        .await?
    {
        app.private_changed_in(&holder, What::about(About::Attention));
    }
    Ok(())
}

/// Clean the places kept before `detect::clean` knew every issuer, once, on
/// the first start after that update.
pub(crate) async fn tidy(db: &PgPool) -> sqlx::Result<()> {
    let old: Vec<(Uuid, Value)> =
        sqlx::query_as("SELECT id,sightings FROM exposure_findings WHERE NOT tidy")
            .fetch_all(db)
            .await?;
    for (id, mut places) in old {
        for place in places.as_array_mut().into_iter().flatten() {
            if let Some(detail) = place["detail"].as_str() {
                place["detail"] = json!(detect::clean(detail, 80));
            }
        }
        sqlx::query("UPDATE exposure_findings SET sightings=$2,tidy=true WHERE id=$1")
            .bind(id)
            .bind(places)
            .execute(db)
            .await?;
    }
    Ok(())
}

/// Note texts the scanner skipped because it was busy, or could not compare
/// with a locked vault's values. Returns the note.
pub(crate) async fn unscanned(app: &App, scope: Scope, skipped: u32) -> sqlx::Result<i64> {
    let place = resolve(&app.db, scope).await?;
    let id = sqlx::query_scalar(
        "INSERT INTO exposure_gaps(run_id,conversation_id,project_id,skipped)
         SELECT $1,$2,p.id,$4 FROM (SELECT $3::uuid) x LEFT JOIN projects p ON p.id=$3
         RETURNING id",
    )
    .bind(place.run)
    .bind(place.chat)
    .bind(place.project)
    .bind(skipped.min(i32::MAX as u32) as i32)
    .fetch_one(&app.db)
    .await?;
    if let Some(owner) = place.owner {
        app.private_changed_in(&owner, What::about(About::Attention));
    }
    Ok(id)
}

/// These notes are settled: their text was compared with the open vault.
pub(crate) async fn compared(app: &App, notes: &[i64]) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM exposure_gaps WHERE id=ANY($1)")
        .bind(notes)
        .execute(&app.db)
        .await?;
    app.changed_in(What::about(About::Attention));
    Ok(())
}

/// Close vault findings whose entry was rotated after they were first seen.
async fn close_rotated(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE exposure_findings f SET status='handled',handled_by='rotation',handled_at=r.at
         FROM (SELECT f2.id,min(e.at) AS at FROM exposure_findings f2
               JOIN vault_events e ON e.entry_id=f2.entry_id AND e.action='rotate' AND e.at>f2.first_seen
               WHERE f2.status='open' AND f2.entry_id IS NOT NULL GROUP BY f2.id) r
         WHERE f.id=r.id AND f.status='open'",
    )
    .execute(db)
    .await?;
    Ok(())
}

/// The latest 200 findings per status this caller may see. The history is
/// ordered by when each finding was handled, not when it was last seen.
async fn visible(
    db: &PgPool,
    login: &str,
    only: Option<Uuid>,
    open: Option<bool>,
) -> sqlx::Result<Vec<Value>> {
    close_rotated(db).await?;
    let sql = format!(
        "WITH ranked AS (
            SELECT f.id,row_number() OVER (PARTITION BY f.status
                ORDER BY coalesce(f.handled_at,f.last_seen) DESC,f.id) AS position
            FROM exposure_findings f WHERE exposure_visible(f,$1) AND ($3::uuid IS NULL OR f.id=$3)
              AND ($4::boolean IS NULL OR (f.status='open')=$4)
         )
         SELECT jsonb_strip_nulls(jsonb_build_object(
            'id',f.id,'project_id',CASE WHEN $2 OR m.login IS NOT NULL THEN f.project_id END,
            'project_name',CASE WHEN $2 OR m.login IS NOT NULL THEN p.name END,
            'kind',CASE WHEN f.entry_id IS NULL THEN 'shape' ELSE 'vault' END,
            'rule',f.rule,'entry_id',f.entry_id,'entry_name',coalesce(v.name,f.entry_name),
            'entry_exists',CASE WHEN f.entry_id IS NOT NULL THEN v.id IS NOT NULL END,
            'entry_project',v.project_id,'key_page',v.kind,
            'count',f.count,'first_seen',f.first_seen,'last_seen',f.last_seen,
            'status',f.status,'handled_by',f.handled_by,'handled_at',f.handled_at,
            'places',(SELECT coalesce(jsonb_agg(jsonb_strip_nulls(jsonb_build_object(
                'at',s->'at','surface',s->'surface','detail',s->'detail','direction',s->'direction',
                'pattern',CASE WHEN f.entry_id IS NULL THEN
                    coalesce(nullif(s->'pattern','null'),jsonb_build_object('rule',f.rule)) END,
                'excepted',f.entry_id IS NULL AND EXISTS(SELECT FROM exposure_exceptions e
                    WHERE coalesce(e.project_id,{NIL})=coalesce(f.project_id,{NIL}) AND e.enabled
                      AND e.pattern=exposure_pattern(s->'pattern',f.rule,f.fingerprint)),
                'passage',s->'passage','own',CASE WHEN c.owner_login=$1 THEN true END,
                'chat',s->'chat','run',s->'run','role',c.role,'chat_title',left(c.title,200)))
                ORDER BY i),'[]')
              FROM jsonb_array_elements(f.sightings) WITH ORDINALITY t(s,i)
              LEFT JOIN conversations c ON c.id=(s->>'chat')::uuid
              WHERE $2 OR coalesce(m.role='admin',false) OR s->>'owner'=$1)))
         FROM ranked JOIN exposure_findings f USING (id) LEFT JOIN projects p ON p.id=f.project_id
         LEFT JOIN members m ON m.project_id=f.project_id AND m.login=$1
         LEFT JOIN vault_entries v ON v.id=f.entry_id
         WHERE ranked.position<=200
         ORDER BY f.status='open' DESC,ranked.position",
    );
    let mut rows: Vec<Value> = sqlx::query_scalar(&sql)
        .bind(login)
        .bind(login == LOCAL)
        .bind(only)
        .bind(open)
        .fetch_all(db)
        .await?;
    // A chat title may quote what was pasted first: never send a value back.
    for row in &mut rows {
        // The old key has to go at the provider too: its page, or nothing.
        let page = row["key_page"]
            .as_str()
            .map(crate::vault::key_pages::key_page);
        row["key_page"] = page.unwrap_or(Value::Null);
        if let Some(places) = row["places"].as_array_mut() {
            for (i, place) in places.iter_mut().enumerate() {
                // The card shows the newest place's lines.
                if i > 0 {
                    place.as_object_mut().map(|p| p.remove("passage"));
                } else if place["passage"].is_object() {
                    Passage::scrub(place);
                }
                if let Some(title) = place["chat_title"].as_str() {
                    place["chat_title"] = json!(detect::clean(title, 60));
                }
            }
        }
    }
    Ok(rows)
}

/// Open findings for Check in.
pub(crate) async fn recent(db: &PgPool, login: &str) -> sqlx::Result<Vec<Value>> {
    visible(db, login, None, Some(true)).await
}

/// Open findings as (project, first seen) for the attention badge.
pub(crate) async fn attention(db: &PgPool, login: &str) -> sqlx::Result<Vec<(Option<Uuid>, i64)>> {
    close_rotated(db).await?;
    sqlx::query_as(
        "SELECT project_id,floor(extract(epoch FROM created_at))::bigint FROM waiting
         WHERE login=$1 AND kind='exposure' ORDER BY created_at LIMIT 200",
    )
    .bind(login)
    .fetch_all(db)
    .await
}

#[derive(Default, serde::Deserialize)]
struct View {
    #[serde(default)]
    open: bool,
    #[serde(default)]
    history: bool,
}

async fn list(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    axum::extract::Query(view): axum::extract::Query<View>,
) -> Api {
    if view.history {
        let findings = visible(&app.db, &login, None, Some(false)).await?;
        return Ok(Json(json!({"findings": findings})));
    }
    let findings = visible(&app.db, &login, None, view.open.then_some(true)).await?;
    let gaps: i64 = {
        let sql = "SELECT count(*) FROM exposure_gaps g LEFT JOIN conversations c ON c.id=g.conversation_id
             LEFT JOIN members m ON m.project_id=g.project_id AND m.login=$1
             WHERE g.at>now()-interval '1 day' AND (CASE WHEN g.project_id IS NULL THEN $2
                ELSE coalesce(m.role='admin',false) OR c.owner_login=$1 END)";
        sqlx::query_scalar(sql)
            .bind(&login)
            .bind(login == LOCAL)
            .fetch_one(&app.db)
            .await?
    };
    let (unscanned, refresh_in): (Vec<Uuid>, Option<i64>) = sqlx::query_as(
        "SELECT coalesce(array_agg(run_id),'{}'), run_ms(min(at)+interval '1 day')-run_ms(now())
         FROM (SELECT g.run_id,min(g.at) AS at FROM exposure_gaps g
               JOIN conversations c ON c.id=g.conversation_id
               WHERE g.run_id IS NOT NULL AND c.owner_login=$1 AND g.at>now()-interval '1 day'
               GROUP BY g.run_id ORDER BY min(g.at),g.run_id LIMIT 100) recent",
    )
    .bind(&login)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(
        json!({"findings": findings, "unscanned": gaps, "unscanned_runs": unscanned, "refresh_in": refresh_in}),
    ))
}

async fn handle(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    set_handled(&app, &login, id, true).await
}

async fn reopen(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    set_handled(&app, &login, id, false).await
}

async fn set_handled(app: &App, login: &str, id: Uuid, handled: bool) -> Api {
    let (set, from) = if handled {
        (
            "status='handled',handled_by=$1,handled_at=now()",
            "f.status='open'",
        )
    } else {
        (
            "status='open',handled_by=NULL,handled_at=NULL",
            "f.status='handled' AND f.handled_by<>'rotation'",
        )
    };
    let sql = format!(
        "UPDATE exposure_findings f SET {set}
         WHERE f.id=$2 AND exposure_visible(f,$1) AND ({from}) RETURNING f.id",
    );
    let changed = sqlx::query_scalar::<_, Uuid>(&sql)
        .bind(login)
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
    let found = visible(&app.db, login, Some(id), None).await?;
    let Some(finding) = found.into_iter().next() else {
        return Err(missing());
    };
    if changed.is_some() {
        let private = finding["kind"] == "vault" || finding["project_id"].is_null();
        if private {
            app.private_changed_in(login, What::about(About::Attention));
        } else {
            let project = finding["project_id"]
                .as_str()
                .and_then(|id| id.parse().ok());
            app.changed_in(
                project
                    .map_or_else(What::default, What::project)
                    .on(About::Attention),
            );
        }
    }
    if !handled && finding["handled_by"] == "rotation" {
        return Err(conflict("Closed by rotation."));
    }
    Ok(Json(json!({"finding": finding})))
}

/// The operator chooses a visible warning, never a client-supplied pattern.
/// Use the same filtered places as the card, including for a member who saw
/// a shared finding under a different key from the most recent sighting.
async fn except(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
) -> Api {
    let finding = visible(&app.db, &login, Some(id), None)
        .await?
        .pop()
        .ok_or_else(missing)?;
    let pattern = &finding["places"][0]["pattern"];
    if pattern.is_null() {
        return Err(missing());
    }
    let mut tx = app.db.begin().await?;
    let (project, fingerprint): (Option<Uuid>, String) = sqlx::query_as(
        "UPDATE exposure_findings SET status='handled',handled_by=$2,handled_at=now()
         WHERE id=$1 AND entry_id IS NULL RETURNING project_id,fingerprint",
    )
    .bind(id)
    .bind(&login)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(&format!(
        "INSERT INTO exposure_exceptions(project_id,pattern,added_by)
         VALUES($1,exposure_pattern($2,NULL,$4),$3)
         ON CONFLICT((coalesce(project_id,{NIL})),pattern) DO UPDATE SET enabled=true,added_by=$3"
    ))
    .bind(project)
    .bind(pattern)
    .bind(&login)
    .bind(&fingerprint)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    detect::forget(&fingerprint);
    match project {
        None => app.private_changed_in(&login, What::about(About::Attention)),
        Some(project) => app.changed_in(What::project(project).on(About::Attention)),
    }
    let saved = visible(&app.db, &login, Some(id), None)
        .await?
        .pop()
        .ok_or_else(missing)?;
    Ok(Json(json!({"finding":saved})))
}

#[derive(Default, serde::Deserialize)]
struct Listing {
    /// Settings for one scope, or match history when neither is selected.
    project: Option<Uuid>,
    #[serde(default)]
    server: bool,
}

async fn exceptions(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Query(query): Query<Listing>,
) -> Api {
    let rows: Vec<Value> = sqlx::query_scalar(&format!(
        "SELECT jsonb_build_object('id',e.id,'project',p.name,'pattern',e.pattern-'fingerprint',
            'builtin',e.builtin,'enabled',e.enabled,'count',n.total,
            'manage',e.project_id IS NULL OR m.role='admin' OR (e.builtin IS NULL AND e.added_by=$1))
         FROM exposure_exceptions e LEFT JOIN projects p ON p.id=e.project_id
         LEFT JOIN members m ON m.project_id=e.project_id AND m.login=$1
         CROSS JOIN LATERAL (
            SELECT count(*) total FROM exposure_matches x WHERE x.exception_id=e.id
                AND (e.project_id IS NULL OR m.role='admin' OR x.owner_login=$1)
         ) n
         WHERE (m.login IS NOT NULL OR (e.project_id IS NULL AND $3))
           AND CASE WHEN $2::uuid IS NULL THEN n.total>0
                    ELSE coalesce(e.project_id,{NIL})=$2 AND (e.enabled OR e.builtin IS NOT NULL) END
         ORDER BY p.name,e.builtin,e.pattern"
    ))
    .bind(&login)
    .bind(if query.server { Some(Uuid::nil()) } else { query.project })
    .bind(login == LOCAL)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!(rows)))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    enabled: bool,
}

async fn change_exception(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(change): Json<Change>,
) -> Api {
    // Removed custom rules can only be added back from a warning.
    sqlx::query_scalar::<_, Uuid>(
        "UPDATE exposure_exceptions e SET enabled=$3
         WHERE e.id=$1 AND ((e.project_id IS NULL AND $4) OR EXISTS (
             SELECT FROM members m WHERE m.project_id=e.project_id AND m.login=$2
               AND (m.role='admin' OR (e.builtin IS NULL AND e.added_by=$2))))
           AND (NOT $3 OR e.builtin IS NOT NULL) RETURNING e.id",
    )
    .bind(id)
    .bind(&login)
    .bind(change.enabled)
    .bind(login == LOCAL)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(json!({})))
}

#[derive(serde::Deserialize)]
struct Page {
    before: Option<i64>,
}

async fn matches(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Query(page): Query<Page>,
) -> Api {
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object('id',x.id,'at',x.at,'surface',x.surface,
            'direction',x.direction,'chat',x.chat,'run',x.run)
         FROM exposure_matches x JOIN exposure_exceptions e ON e.id=x.exception_id
         LEFT JOIN members m ON m.project_id=e.project_id AND m.login=$1
         WHERE e.id=$2 AND CASE WHEN e.project_id IS NULL THEN $4
             ELSE m.login IS NOT NULL AND (m.role='admin' OR x.owner_login=$1) END
           AND ($3::bigint IS NULL OR x.id<$3) ORDER BY x.id DESC LIMIT 50",
    )
    .bind(&login)
    .bind(id)
    .bind(page.before)
    .bind(login == LOCAL)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!(rows)))
}

#[cfg(test)]
mod tests;
