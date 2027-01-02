//! Shared planning records. Owner-only run links are resolved independently.
//! Serialize graph edits for one project so two simultaneous moves cannot
//! bypass a split or create a cycle together.
pub(crate) mod scope;
pub(crate) mod specs;
pub(crate) mod splits;

use crate::{
    Api, ApiError, App,
    api::text,
    auth::Operator,
    bad,
    changes::{About, What},
    conflict, teammates,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Extension, Path, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

type Tx<'a> = Transaction<'a, Postgres>;
type Actor = Extension<Operator>;
// Each projected card contributes one independently replaceable value to
// the list mark. Links have their own mark and do not change in a move.
const CARD_STAMP: &str = "hashtextextended(concat(f.id,':',f.xmin,':',n.xmin),0)";

pub(crate) struct AskSource {
    pub feature_id: Option<Uuid>,
    pub chat_title: String,
    pub prompt: String,
}

// On a clean handoff, the fixed review/split prompt alone cannot identify
// a previous consultation. Never replay a private body or a stale proposal.
pub(crate) async fn prior_reference(
    app: &App,
    project: Uuid,
    chat: Uuid,
    login: &str,
) -> sqlx::Result<Option<Value>> {
    sqlx::query_scalar(
        "SELECT CASE WHEN c.role='REV' THEN jsonb_build_object(
            'spec',jsonb_build_object('number',s.number,'title',s.title,'revision',s.revision),
            'feature',coalesce(s.feature_ref,CASE WHEN r.feature_id IS NOT NULL
                THEN jsonb_build_object('label','unavailable') END))
         ELSE jsonb_build_object('stream',jsonb_build_object('number',p.number,'name',p.snapshot->>'name')) END
         FROM conversations c JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         JOIN runs r ON r.conversation_id=c.id
         LEFT JOIN spec_reviews s ON s.run_id=r.id
         LEFT JOIN stream_splits p ON p.run_id=r.id
         WHERE c.project_id=$1 AND c.id=$2 AND c.owner_login=$3 AND r.status='complete'
           AND ((c.role='REV' AND s.run_id IS NOT NULL) OR (c.role='PLN' AND p.run_id IS NOT NULL))
         ORDER BY r.created_at,r.id LIMIT 1",
    )
    .bind(project)
    .bind(chat)
    .bind(login)
    .fetch_optional(&app.db)
    .await
}

pub fn routes() -> Router<App> {
    Router::new()
        .merge(specs::routes())
        .route(
            "/api/projects/{id}/stream-splits/{run}",
            get(splits::preview),
        )
        .route("/api/projects/{id}/plan", get(index))
        .route("/api/projects/{id}/docs/{doc}", get(document))
        .route("/api/projects/{id}/docs/{doc}/history", get(history))
        .route(
            "/api/projects/{id}/docs/{doc}/history/{revision}",
            get(revision),
        )
        .route(
            "/api/projects/{id}/docs",
            post(save_document).layer(DefaultBodyLimit::max(3 * 1024 * 1024)),
        )
        .route("/api/projects/{id}/features", post(save_feature))
        .route("/api/projects/{id}/streams", post(create_stream))
        .route("/api/projects/{id}/split", post(split))
        .route("/api/projects/{id}/flags", post(save_flag))
}

async fn index(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Query(selection): Query<PlanSelection>,
) -> Api {
    Ok(Json(read_plan(&app, &app.db, pid, &login, &selection).await?))
}

async fn read_plan<'e>(
    app: &App,
    db: impl sqlx::PgExecutor<'e>,
    pid: Uuid,
    login: &str,
    selection: &PlanSelection,
) -> Api<Value> {
    let collation = crate::api::search_collation(&app.db, !selection.query.trim().is_empty()).await?;
    let query = include_str!("plan.sql")
        .replace("/* delivery */", include_str!("plan_delivery.sql"))
        .replace("/* card stamp */", CARD_STAMP)
        .replace("/* search collation */", &collation);
    Ok(sqlx::query_scalar::<_, Value>(&query)
        .bind(pid)
        .bind(login)
        .bind(teammates::owner(app))
        .bind(parse_parts(selection.parts.as_deref())?)
        .bind(selection.item)
        .bind(selection.details)
        .bind(selection.query.trim())
        .fetch_one(db)
        .await?)
}

#[derive(Default, Deserialize)]
struct PlanSelection {
    parts: Option<String>,
    item: Option<Uuid>,
    #[serde(default)]
    details: bool,
    #[serde(default)]
    query: String,
}

fn parse_parts(parts: Option<&str>) -> Api<Option<Vec<&str>>> {
    let parts = parts.map(|p| p.split(',').collect::<Vec<_>>());
    if parts.as_ref().is_some_and(|p| p.iter().any(|part| !matches!(*part,
        "streams" | "features" | "feature_refs" | "chat_features" | "docs" | "doc_refs"
        | "flags" | "flag_refs" | "runs" | "delivery" | "criteria_matches"
    ))) {
        return Err(bad("Unknown plan part."));
    }
    Ok(parts)
}

pub(crate) async fn marks(db: &sqlx::PgPool, pid: Option<Uuid>, login: &str, parts: &str) -> Api<Value> {
    let query = include_str!("plan_marks.sql").replace("/* delivery */",
        &include_str!("plan_delivery.sql").replace("$5", "$4"))
        .replace("/* card stamp */", CARD_STAMP);
    let value = sqlx::query_scalar::<_, Value>(&query)
        .bind(pid)
        .bind(login)
        .bind(parse_parts(Some(parts))?)
        .bind(Option::<Uuid>::None)
        .fetch_optional(db)
        .await?;
    Ok(value.unwrap_or_else(|| serde_json::json!({})))
}
async fn document(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((pid, id)): Path<(Uuid, Uuid)>,
) -> Api {
    let doc = sqlx::query_scalar(
        "SELECT to_jsonb(d)||jsonb_build_object('number',n.number,
             'feature_ref',feature_reference(d.project_id,d.feature_id),
             'changed_by',credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$4))
        FROM documents d JOIN members m USING(project_id)
        JOIN document_numbers n ON n.document_id=d.id
        WHERE d.project_id=$1 AND d.id=$2 AND m.login=$3",
    )
    .bind(pid)
    .bind(id)
    .bind(login)
    .bind(teammates::owner(&app))
    .fetch_one(&app.db)
    .await?;
    Ok(Json(doc))
}

async fn history(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((pid, id)): Path<(Uuid, Uuid)>,
) -> Api {
    let rows = sqlx::query_scalar(
        "SELECT jsonb_build_object('revision',d.revision,'number',n.number,'history',ARRAY(
            SELECT to_jsonb(h) FROM (
                SELECT document_id AS id,n.number,title,kind,feature_id,feature_ref,revision,updated_at,retired,false AS frozen,
                    credit(changed_by,changed_via,(SELECT sole_member($1)),$4) AS changed_by
                FROM document_revisions WHERE document_id=d.id ORDER BY revision DESC
            ) h))
         FROM documents d JOIN members m USING(project_id)
         JOIN document_numbers n ON n.document_id=d.id
         WHERE d.project_id=$1 AND d.id=$2 AND m.login=$3 AND NOT d.frozen",
    )
    .bind(pid)
    .bind(id)
    .bind(login)
    .bind(teammates::owner(&app))
    .fetch_one(&app.db)
    .await?;
    Ok(Json(rows))
}

async fn revision(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((pid, id, revision)): Path<(Uuid, Uuid, i32)>,
) -> Api {
    let doc = sqlx::query_scalar(
        "SELECT (to_jsonb(h)-'document_id'-'changed_via') || jsonb_build_object('id',d.id,'number',n.number,'frozen',false,
             'changed_by',credit(h.changed_by,h.changed_via,(SELECT sole_member($1)),$5))
         FROM documents d JOIN members m USING(project_id)
         JOIN document_numbers n ON n.document_id=d.id
         JOIN document_revisions h ON h.document_id=d.id
         WHERE d.project_id=$1 AND d.id=$2 AND m.login=$3 AND NOT d.frozen AND h.revision=$4",
    )
    .bind(pid)
    .bind(id)
    .bind(login)
    .bind(revision)
    .bind(teammates::owner(&app))
    .fetch_one(&app.db)
    .await?;
    Ok(Json(doc))
}

pub(crate) async fn editing(app: &App, pid: Uuid, login: &str) -> Api<Tx<'static>> {
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "SELECT p.id FROM projects p JOIN members m ON m.project_id=p.id
        WHERE p.id=$1 AND m.login=$2 FOR UPDATE OF p FOR SHARE OF m",
    )
    .bind(pid)
    .bind(login)
    .fetch_one(&mut *tx)
    .await?;
    teammates::acting(&mut tx, login, None).await?;
    sqlx::query("UPDATE projects SET plan_revision=plan_revision+1 WHERE id=$1")
        .bind(pid)
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}
// Read the trigger-assigned number and canonical title under the edit lock.
const STREAM_RECEIPT: &str = "SELECT jsonb_build_object('id',s.id,'number',n.number,'name',s.name)
    FROM streams s JOIN stream_numbers n ON n.stream_id=s.id WHERE s.id=$1";
pub(crate) const DOC_RECEIPT: &str =
    "SELECT jsonb_build_object('id',d.id,'number',n.number,'title',d.title,
      'kind',d.kind,'revision',d.revision,'feature_id',d.feature_id,
      'feature_ref',feature_reference(d.project_id,d.feature_id))
    FROM documents d JOIN document_numbers n ON n.document_id=d.id WHERE d.id=$1";

pub(crate) async fn finish(
    app: &App,
    mut tx: Tx<'_>,
    project: Uuid,
    id: Uuid,
    query: &'static str,
) -> Api {
    let receipt = sqlx::query_scalar(query)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    // Streams, features and specs show in chats and on cards too. Flags and
    // what was never a spec do not.
    let apart = query == FLAG_RECEIPT
        || query == DOC_RECEIPT
            && !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT FROM document_revisions WHERE document_id=$1 AND kind='spec')
                     OR EXISTS(SELECT FROM documents WHERE id=$1 AND kind='spec')",
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    let what = What::project(project);
    app.changed_in(if apart { what.on(About::Records) } else { what });
    Ok(Json(receipt))
}

/// A text of one record. Too long, it says what to do about it.
fn validate(what: &str, s: &str, limit: usize) -> Api<()> {
    if s.contains('\0') {
        return Err(bad("Text is invalid."));
    }
    if s.len() > limit {
        return Err(crate::ApiError(
            axum::http::StatusCode::BAD_REQUEST,
            too_long(what, s.len(), limit),
        ));
    }
    Ok(())
}
/// What an agent or a person does about a text that is too long.
pub(crate) fn too_long(what: &str, size: usize, limit: usize) -> String {
    format!(
        "{what} is {} KiB; the most is {} KiB. Split it into parts and save each one, or keep the summary here and put the detail in a linked document.",
        size.div_ceil(1024),
        limit / 1024
    )
}
async fn check_feature(tx: &mut Tx<'_>, pid: Uuid, id: Option<Uuid>) -> Api<()> {
    if let Some(id) = id {
        sqlx::query("SELECT id FROM features WHERE project_id=$1 AND id=$2")
            .bind(pid)
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
    }
    Ok(())
}
#[derive(Deserialize)]
struct Stream {
    name: String,
    #[serde(default)]
    purpose: String,
    #[serde(default)]
    features: Vec<Uuid>,
}
async fn insert_stream(tx: &mut Tx<'_>, pid: Uuid, parent: Option<Uuid>, s: &Stream) -> Api<Uuid> {
    text(&s.purpose, 512).or_else(|e| {
        if s.purpose.trim().is_empty() {
            Ok("")
        } else {
            Err(e)
        }
    })?;
    let id = sqlx::query_scalar(
        "INSERT INTO streams(project_id,parent_id,name,purpose)
        VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(pid)
    .bind(parent)
    .bind(text(&s.name, 90)?)
    .bind(s.purpose.trim())
    .fetch_optional(&mut **tx)
    .await?;
    id.ok_or_else(|| conflict("That stream name is already in use."))
}
async fn create_stream(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(s): Json<Stream>,
) -> Api {
    let mut tx = editing(&app, pid, &login).await?;
    let id = insert_stream(&mut tx, pid, None, &s).await?;
    finish(&app, tx, pid, id, STREAM_RECEIPT).await
}
#[derive(Deserialize)]
struct Split {
    id: Uuid,
    children: Vec<Stream>,
    proposal_run_id: Option<Uuid>,
}
async fn split(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(s): Json<Split>,
) -> Api {
    let mut tx = editing(&app, pid, &login).await?;
    if s.children.len() < 2 {
        return Err(bad("Choose at least two substreams."));
    }
    check_destination(&mut tx, pid, s.id).await?;
    if let Some(run) = s.proposal_run_id {
        splits::check(&mut tx, pid, &login, run, s.id).await?;
    }
    for child in &s.children {
        let id = insert_stream(&mut tx, pid, Some(s.id), child).await?;
        // Bump revisions for stale editors, but keep the board's chronology.
        // A bulk reclassification should not move every card to the front.
        let moved = sqlx::query(
            "UPDATE features SET stream_id=$1,revision=revision+1
            WHERE project_id=$2 AND stream_id=$3 AND id=ANY($4)",
        )
        .bind(id)
        .bind(pid)
        .bind(s.id)
        .bind(&child.features)
        .execute(&mut *tx)
        .await?;
        if moved.rows_affected() != child.features.len() as u64 {
            return Err(conflict(
                "Cards changed or were assigned twice. Reopen Split stream.",
            ));
        }
    }
    if sqlx::query("SELECT id FROM features WHERE project_id=$1 AND stream_id=$2")
        .bind(pid)
        .bind(s.id)
        .fetch_optional(&mut *tx)
        .await?
        .is_some()
    {
        return Err(conflict("Assign every card before splitting this stream."));
    }
    finish(&app, tx, pid, s.id, STREAM_RECEIPT).await
}
async fn check_destination(tx: &mut Tx<'_>, pid: Uuid, id: Uuid) -> Api<()> {
    if !sqlx::query_scalar::<_, bool>(
        "SELECT NOT EXISTS(SELECT FROM streams WHERE project_id=$1 AND parent_id=$2)
        FROM streams WHERE project_id=$1 AND id=$2",
    )
    .bind(pid)
    .bind(id)
    .fetch_one(&mut **tx)
    .await?
    {
        return Err(conflict("This stream is a summary. Choose a substream."));
    }
    Ok(())
}

#[derive(Deserialize)]
pub(crate) struct Feature {
    pub id: Option<Uuid>,
    pub title: String,
    pub stream_id: Option<Uuid>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub criteria: String,
    pub status: String,
    #[serde(default)]
    pub blockers: Vec<Uuid>,
    #[serde(default)]
    pub decisions: Vec<Uuid>,
}
pub(crate) const FEATURE_RECEIPT: &str =
    "SELECT feature_reference(project_id,id) FROM features WHERE id=$1";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardMove {
    id: Uuid,
    status: String,
}

enum FeatureSave {
    Full(Feature),
    Move(CardMove),
}

impl FeatureSave {
    fn read(body: &RawValue) -> Result<Self, axum::extract::rejection::JsonRejection> {
        let Json(fields) = Json::<Value>::from_bytes(body.get().as_bytes())?;
        let full = fields.get("id").is_none()
            || ["title", "stream_id", "summary", "criteria", "blockers", "decisions"]
                .iter()
                .any(|field| fields.get(field).is_some());
        if full {
            Json::<Feature>::from_bytes(body.get().as_bytes()).map(|Json(card)| Self::Full(card))
        } else {
            Json::<CardMove>::from_bytes(body.get().as_bytes()).map(|Json(card)| Self::Move(card))
        }
    }
}

async fn save_feature(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(body): Json<Box<RawValue>>,
) -> Api {
    let save = FeatureSave::read(&body).map_err(|error| ApiError(error.status(), error.body_text()))?;
    let mut tx = editing(&app, pid, &login).await?;
    match save {
        FeatureSave::Full(f) => {
            let id = save_feature_in(&mut tx, pid, f).await?;
            finish(&app, tx, pid, id, FEATURE_RECEIPT).await
        }
        FeatureSave::Move(CardMove { id, status }) => {
            check_feature_status(&status)?;
            let previous: i64 = sqlx::query_scalar(&format!(
                "SELECT {CARD_STAMP} FROM features f JOIN feature_numbers n ON n.feature_id=f.id
                 WHERE f.project_id=$1 AND f.id=$2",
            ))
            .bind(pid)
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
            settle_on_move(&mut tx, pid, Some(id), &status).await?;
            move_feature(&mut tx, pid, id, &status).await?;
            let plan = read_plan(&app, &mut *tx, pid, &login, &PlanSelection {
                parts: Some("features,delivery".into()), item: Some(id), ..Default::default()
            }).await?;
            let mut card = plan["features"][0].clone();
            card["delivered"] = plan["delivery"][0]["delivered"].clone();
            card["release"] = plan["delivery"][0]["release"].clone();
            card["previous_stamp"] = serde_json::json!(previous.to_string());
            tx.commit().await?;
            app.changed_in(What::project(pid).on(About::Work));
            Ok(Json(card))
        }
    }
}

fn check_feature_status(status: &str) -> Api<()> {
    if !matches!(
        status,
        "brainstorm" | "long_term" | "near_term" | "next" | "in_progress" | "shipped" | "retired"
    ) {
        return Err(bad("Unknown roadmap status."));
    }
    Ok(())
}

async fn settle_on_move(tx: &mut Tx<'_>, pid: Uuid, id: Option<Uuid>, status: &str) -> sqlx::Result<()> {
    // Moved by hand, a card is where the person wants it: no release ships it
    // from there, and one that a release shipped no longer names it.
    sqlx::query(
        "UPDATE delivery_cards k SET state='settled' FROM features f
         WHERE f.id=$1 AND f.project_id=$2 AND f.status<>$3 AND k.feature_id=f.id
           AND (k.state IN ('asked','built') AND $3<>'in_progress' OR k.state='shipped' AND k.release_id IS NOT NULL)",
    )
    .bind(id)
    .bind(pid)
    .bind(status)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Every check of a roadmap save, inside the caller's `editing` lock. Agents
/// (`records`) save through here as well.
pub(crate) async fn save_feature_in(tx: &mut Tx<'_>, pid: Uuid, f: Feature) -> Api<Uuid> {
    if let Some(id) = f.stream_id {
        check_destination(tx, pid, id).await?;
    }
    check_feature_status(&f.status)?;
    validate("This card's acceptance criteria", &f.criteria, 16384)?;
    validate("This card's summary", &f.summary, 16384)?;
    let closed = matches!(f.status.as_str(), "shipped" | "retired");
    settle_on_move(tx, pid, f.id, &f.status).await?;
    let id=sqlx::query_scalar(if f.id.is_some(){
        "UPDATE features SET stream_id=$1,title=$2,summary=$3,criteria=$4,status=$5,revision=revision+1,updated_at=now()
         WHERE project_id=$6 AND id=$7 RETURNING id"
    }else{
        "INSERT INTO features(stream_id,title,summary,criteria,status,project_id)
         SELECT $1,$2,$3,$4,$5,$6 WHERE $7::uuid IS NULL RETURNING id"
    }).bind(f.stream_id).bind(text(&f.title,240)?).bind(f.summary).bind(f.criteria).bind(f.status)
        .bind(pid).bind(f.id).fetch_one(&mut **tx).await?;
    if closed {
        settle_card(tx, id).await?;
    }
    sqlx::query("DELETE FROM feature_blockers WHERE feature_id=$1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    // A decision retired meanwhile stays linked as long as nobody takes it off.
    sqlx::query("DELETE FROM feature_decisions fd USING decisions d WHERE fd.feature_id=$1 AND d.id=fd.decision_id AND NOT d.memory AND d.id<>ALL($2)")
        .bind(id)
        .bind(&f.decisions)
        .execute(&mut **tx)
        .await?;
    if !f.blockers.is_empty() {
        let cycle: bool = sqlx::query_scalar(
            "WITH RECURSIVE deps(id) AS (
            SELECT id FROM features WHERE project_id=$1 AND id=ANY($2)
            UNION SELECT blocker_id FROM feature_blockers b JOIN deps d ON d.id=b.feature_id
        ) SELECT EXISTS(SELECT FROM deps WHERE id=$3)",
        )
        .bind(pid)
        .bind(&f.blockers)
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
        if cycle {
            return Err(bad("This dependency would create a cycle."));
        }
        let result=sqlx::query("INSERT INTO feature_blockers SELECT $1,id FROM features WHERE project_id=$2 AND id=ANY($3)")
            .bind(id).bind(pid).bind(&f.blockers).execute(&mut **tx).await?;
        if result.rows_affected() != f.blockers.len() as u64 {
            return Err(bad("Invalid feature dependency."));
        }
    }
    if !f.decisions.is_empty() {
        // A card links longer records only. A line holds for its stream and is on no card.
        let valid: i64 = sqlx::query_scalar(
            "WITH selected AS (
                SELECT id FROM decisions d WHERE project_id=$2 AND id=ANY($3) AND NOT memory
                    AND (status='active' OR EXISTS(
                        SELECT FROM feature_decisions WHERE feature_id=$1 AND decision_id=d.id))
             ), linked AS (
                INSERT INTO feature_decisions SELECT $1,id FROM selected ON CONFLICT DO NOTHING
             ) SELECT count(*) FROM selected",
        )
        .bind(id)
        .bind(pid)
        .bind(&f.decisions)
        .fetch_one(&mut **tx)
        .await?;
        if valid != f.decisions.len() as i64 {
            return Err(bad("Choose active decisions from this project."));
        }
    }
    Ok(id)
}

/// A closed card answers what its deliveries asked about it.
async fn settle_card(tx: &mut Tx<'_>, id: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE delivery_cards SET state='settled' WHERE feature_id=$1 AND state IN ('asked','built','kept','left')",
    )
    .bind(id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Move a card and change nothing else on it. Returns where it stood, or
/// None when it was there already.
pub(crate) async fn move_feature(
    tx: &mut Tx<'_>,
    pid: Uuid,
    id: Uuid,
    status: &str,
) -> sqlx::Result<Option<String>> {
    if matches!(status, "shipped" | "retired") {
        settle_card(tx, id).await?;
    }
    sqlx::query_scalar(
        "UPDATE features f SET status=$3,revision=f.revision+1,updated_at=now()
         FROM (SELECT id,status FROM features WHERE project_id=$1 AND id=$2 AND status<>$3 FOR UPDATE) b
         WHERE f.id=b.id RETURNING b.status",
    )
    .bind(pid)
    .bind(id)
    .bind(status)
    .fetch_optional(&mut **tx)
    .await
}

#[derive(Deserialize)]
pub(crate) struct Document {
    pub id: Option<Uuid>,
    pub title: String,
    pub body: String,
    pub kind: String,
    pub feature_id: Option<Uuid>,
    #[serde(default)]
    pub retired: bool,
}
/// A document save: the saved document, or one that already read so.
pub(crate) enum Saved {
    Changed(Uuid),
    Unchanged(Uuid),
}
async fn save_document(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(d): Json<Document>,
) -> Api {
    let mut tx = editing(&app, pid, &login).await?;
    match save_document_in(&mut tx, pid, d).await? {
        Saved::Changed(id) => finish(&app, tx, pid, id, DOC_RECEIPT).await,
        Saved::Unchanged(id) => {
            // Undo the optimistic plan revision bump in editing() too.
            let receipt = sqlx::query_scalar(DOC_RECEIPT)
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
            tx.rollback().await?;
            Ok(Json(receipt))
        }
    }
}
/// Every check of a document save, inside the caller's `editing` lock. The
/// last save wins: what it replaces is archived as a revision. Only a frozen
/// document is refused.
pub(crate) async fn save_document_in(tx: &mut Tx<'_>, pid: Uuid, d: Document) -> Api<Saved> {
    check_feature(tx, pid, d.feature_id).await?;
    if !matches!(d.kind.as_str(), "spec" | "doc") {
        return Err(bad("Unknown document type."));
    }
    if d.body.trim().is_empty() {
        return Err(bad("Enter some Markdown."));
    }
    // Every saved document opens in MD Converter.
    if let Some(reason) = crate::markdown::unreadable(d.body.as_bytes()) {
        return Err(crate::ApiError(axum::http::StatusCode::BAD_REQUEST, reason));
    }
    let title = text(&d.title, 240)?;
    let id = if let Some(id) = d.id {
        let changed = sqlx::query_scalar::<_, bool>(include_str!("planning/save_document.sql"))
            .bind(d.feature_id)
            .bind(title)
            .bind(d.body)
            .bind(d.kind)
            .bind(d.retired)
            .bind(pid)
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| {
                conflict("This document is frozen. Start a new draft to continue it.")
            })?;
        if !changed {
            return Ok(Saved::Unchanged(id));
        }
        // Keep a contiguous window. Four full-size Markdown saves fit in
        // the byte budget, and short edits never retain more than 20.
        sqlx::query(
            "WITH sizes AS (
                SELECT revision,row_number() OVER w AS n,sum(octet_length(body)) OVER w AS bytes
                FROM document_revisions WHERE document_id=$1 WINDOW w AS (ORDER BY revision DESC)
             ) DELETE FROM document_revisions h USING sizes s
             WHERE h.document_id=$1 AND h.revision=s.revision
               AND (s.n>20 OR (s.n>1 AND s.bytes>4194304))",
        )
        .bind(id)
        .execute(&mut **tx)
        .await?;
        id
    } else {
        sqlx::query_scalar(
            "INSERT INTO documents(feature_id,title,body,kind,retired,project_id)
             VALUES ($1,$2,$3,$4,$5,$6) RETURNING id",
        )
        .bind(d.feature_id)
        .bind(title)
        .bind(d.body)
        .bind(d.kind)
        .bind(d.retired)
        .bind(pid)
        .fetch_one(&mut **tx)
        .await?
    };
    Ok(Saved::Changed(id))
}
/// A field that can be left out (as it is) or sent as null (none).
fn sent<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<Uuid>>, D::Error> {
    Option::deserialize(d).map(Some)
}
#[derive(Deserialize, Default)]
pub(crate) struct Flag {
    pub id: Option<Uuid>,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub feature_id: Option<Uuid>,
    #[serde(default)]
    pub resolved: bool,
    /// high, medium or low. Left out: as it is, medium for a new flag.
    pub priority: Option<String>,
    /// Its own stream, which counts while its feature has none.
    #[serde(default, deserialize_with = "sent")]
    pub stream_id: Option<Option<Uuid>>,
    /// Who is next: you, agent or outside. Left out: as it is, agent for a
    /// new flag.
    pub next_up: Option<String>,
    /// What a role says became of it: fixed or duplicate. Agents only; it
    /// goes when the flag closes or opens again.
    #[serde(skip)]
    pub reported: Option<Option<&'static str>>,
}
pub(crate) const FLAG_RECEIPT: &str =
    "SELECT jsonb_build_object('id',f.id,'number',n.number,'title',f.title)
    FROM flags f JOIN flag_numbers n ON n.flag_id=f.id WHERE f.id=$1";
async fn save_flag(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(f): Json<Flag>,
) -> Api {
    let mut tx = editing(&app, pid, &login).await?;
    let id = save_flag_in(&mut tx, pid, f).await?;
    finish(&app, tx, pid, id, FLAG_RECEIPT).await
}
/// Every check of a flag save, inside the caller's `editing` lock.
pub(crate) async fn save_flag_in(tx: &mut Tx<'_>, pid: Uuid, f: Flag) -> Api<Uuid> {
    check_feature(tx, pid, f.feature_id).await?;
    if let Some(Some(stream)) = f.stream_id {
        sqlx::query("SELECT id FROM streams WHERE project_id=$1 AND id=$2")
            .bind(pid)
            .bind(stream)
            .fetch_one(&mut **tx)
            .await?;
    }
    validate("This flag", &f.body, 16384)?;
    if !matches!(
        f.priority.as_deref(),
        None | Some("high" | "medium" | "low")
    ) {
        return Err(bad("A flag's priority is high, medium or low."));
    }
    if !matches!(
        f.next_up.as_deref(),
        None | Some("you" | "agent" | "outside")
    ) {
        return Err(bad("Next on a flag is you, agent or outside."));
    }
    let id=sqlx::query_scalar(if f.id.is_some(){
        "UPDATE flags SET feature_id=$1,title=$2,body=$3,resolved=$4,priority=coalesce($7,priority),
            stream_id=CASE WHEN $8 THEN $9 ELSE stream_id END,next_up=coalesce($10,next_up),
            reported=CASE WHEN resolved<>$4 THEN NULL WHEN $11 THEN $12 ELSE reported END,
            updated_at=now(),revision=revision+1
         WHERE project_id=$5 AND id=$6 RETURNING id"
    }else{
        "INSERT INTO flags(feature_id,title,body,resolved,project_id,priority,stream_id,next_up,reported)
         SELECT $1,$2,$3,$4,$5,coalesce($7,'medium'),CASE WHEN $8 THEN $9 END,coalesce($10,'agent'),CASE WHEN $11 THEN $12 END
         WHERE $6::uuid IS NULL RETURNING id"
    }).bind(f.feature_id).bind(text(&f.title,240)?).bind(f.body).bind(f.resolved)
        .bind(pid).bind(f.id).bind(f.priority)
        .bind(f.stream_id.is_some()).bind(f.stream_id.flatten()).bind(f.next_up)
        .bind(f.reported.is_some()).bind(f.reported.flatten())
        .fetch_one(&mut **tx).await?;
    Ok(id)
}

// Compare just what the launch form shows, under the same project lock as
// snapshot(). Flags and decisions come from current records at launch.
pub(crate) async fn check_scope(tx: &mut Tx<'_>, pid: Uuid, id: Uuid, expected: &Value) -> Api<()> {
    let matches = sqlx::query_scalar::<_, bool>(
        "SELECT $3::jsonb=jsonb_build_object(
            'title',f.title,'summary',f.summary,'criteria',f.criteria,
            'specs',coalesce((SELECT jsonb_object_agg(d.id,d.revision) FROM documents d
                WHERE d.feature_id=f.id AND d.kind='spec' AND NOT d.retired AND NOT d.frozen),'{}'),
            'blockers',coalesce((SELECT jsonb_object_agg(b.id,b.title) FROM feature_blockers x
                JOIN features b ON b.id=x.blocker_id WHERE x.feature_id=f.id AND b.status<>'shipped'),'{}'))
         FROM features f WHERE f.project_id=$1 AND f.id=$2",
    )
    .bind(pid)
    .bind(id)
    .bind(expected)
    .fetch_optional(&mut **tx)
    .await?;
    if matches != Some(true) {
        return Err(conflict(
            "Linked scope changed. Check the current requirements before starting.",
        ));
    }
    Ok(())
}

/// Keep the scope as it was when the operator queued this turn. Never attach
/// retired documents, frozen sprint history or other operators' chat.
pub async fn snapshot(tx: &mut Tx<'_>, pid: Uuid, id: Uuid, include_specs: bool) -> Api<String> {
    let (number, title, summary, criteria, stream) = sqlx::query_as::<
        _,
        (i32, String, String, String, Option<String>),
    >(
        "SELECT n.number,f.title,f.summary,f.criteria,'#'||sn.number||' · '||s.name FROM features f
             JOIN feature_numbers n ON n.project_id=f.project_id AND n.feature_id=f.id
             LEFT JOIN streams s ON s.id=f.stream_id AND s.project_id=f.project_id
             LEFT JOIN stream_numbers sn ON sn.stream_id=s.id WHERE f.project_id=$1 AND f.id=$2",
    )
    .bind(pid)
    .bind(id)
    .fetch_one(&mut **tx)
    .await?;
    // Keep host-generated URLs together on one line, outside the human
    // scope returned by turns.sql. No project prose goes into this header.
    let mut links = format!("Project links (feature then specs) ?tab=roadmap&feature={id}");
    let mut result = format!(
        "Feature #{number} · {title}\nStream: {}\n{summary}\nAcceptance criteria:\n{criteria}\n",
        stream.as_deref().unwrap_or("Unassigned")
    );
    let related = sqlx::query_scalar::<_, String>(
        "SELECT 'Dependency ('||f.status||'): #'||n.number||' · '||f.title AS label FROM features f
        JOIN feature_numbers n ON n.project_id=f.project_id AND n.feature_id=f.id
        JOIN feature_blockers b ON b.blocker_id=f.id WHERE b.feature_id=$1 AND f.project_id=$2
        ORDER BY label LIMIT 20",
    )
    .bind(id)
    .bind(pid)
    .fetch_all(&mut **tx)
    .await?;
    for note in related {
        result.push_str(&format!("{note}\n"));
    }
    result.push_str(&crate::flags::on_feature(tx, pid, id).await?);
    if !include_specs {
        return Ok(format!("{links}\n{result}"));
    }
    let specs = sqlx::query_as::<_, (Uuid, i32, String, i32, String)>(
        "SELECT d.id,n.number,d.title,d.revision,left(d.body,32769)
         FROM documents d JOIN document_numbers n ON n.document_id=d.id
         WHERE d.feature_id=$1 AND d.project_id=$2 AND NOT retired AND NOT frozen AND kind='spec'
         ORDER BY updated_at DESC,d.id",
    )
    .bind(id)
    .bind(pid)
    .fetch_all(&mut **tx)
    .await?;
    // Show 32 KiB of Markdown and name every other spec, so the list is
    // complete whatever its size.
    let mut remaining = 32768;
    for (document, document_number, title, revision, body) in specs {
        links.push_str(&format!(" ?tab=docs&doc={document}"));
        if body.len() > remaining {
            result.push_str(&scope::pointer("spec", document_number, &title));
            continue;
        }
        remaining -= body.len();
        result.push_str(&format!(
            "Linked spec: #{document_number} · {title} (revision {revision})\n{body}\n"
        ));
    }
    Ok(format!("{links}\n{result}"))
}
