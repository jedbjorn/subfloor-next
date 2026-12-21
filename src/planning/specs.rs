//! An optional REV Ask owns a private snapshot. Only the first turn has
//! this association, even if a later request repeats its words verbatim.
use super::{Actor, AskSource, Tx};
use crate::{Api, App, auth::Operator, bad, conflict};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::get,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/docs/{doc}/reviews", get(reviews))
        .route("/api/projects/{id}/spec-reviews/{run}", get(review))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    document_id: Uuid,
    revision: i32,
}

impl Request {
    // submit holds the project and membership locks and has already
    // resolved duplicate receipts. The document stays pinned until commit.
    pub async fn source(&self, tx: &mut Tx<'_>, pid: Uuid) -> Api<AskSource> {
        let (feature_id, title, size) = sqlx::query_as::<_, (Option<Uuid>, String, i32)>(
            "SELECT d.feature_id,'Review spec #'||n.number||' · '||d.title||' (revision '||d.revision||')'
                 ||coalesce(' · Feature #'||fn.number||' · '||f.title,''),octet_length(d.body)
             FROM documents d JOIN document_numbers n ON n.document_id=d.id
             LEFT JOIN features f ON f.project_id=d.project_id AND f.id=d.feature_id
             LEFT JOIN feature_numbers fn ON fn.feature_id=f.id
             WHERE d.project_id=$1 AND d.id=$2 AND d.revision=$3
               AND kind='spec' AND NOT retired AND NOT frozen FOR SHARE OF d",
        )
        .bind(pid)
        .bind(self.document_id)
        .bind(self.revision)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            conflict("Reopen the latest saved, active spec before asking for a review.")
        })?;
        if size > 32768 {
            return Err(bad(
                "Review accepts up to 32 KiB of Markdown. Shorten or split this spec before sending.",
            ));
        }
        Ok(AskSource {
            feature_id,
            chat_title: title,
            // Leave all shared text out of the trusted request, including
            // titles that could otherwise activate manual skills by name.
            prompt: "Review this saved spec.\n\nCould DEV implement this revision and REV verify success? Give a concise verdict considering dependencies, feasible tests and likely real use. Identify material gaps or ambiguities, their consequences and the smallest useful clarifications.".into(),
        })
    }

    pub async fn bind(&self, tx: &mut Tx<'_>, pid: Uuid, run: Uuid) -> Api<()> {
        sqlx::query(
            "INSERT INTO spec_reviews(run_id,document_id,revision,title,body,number,feature_ref)
             SELECT $1,d.id,d.revision,d.title,d.body,n.number,feature_reference(d.project_id,d.feature_id)
             FROM documents d JOIN document_numbers n ON n.document_id=d.id
             WHERE d.project_id=$2 AND d.id=$3 AND d.revision=$4 RETURNING run_id",
        )
        .bind(run)
        .bind(pid)
        .bind(self.document_id)
        .bind(self.revision)
        .fetch_one(&mut **tx)
        .await?;
        Ok(())
    }
}

async fn reviews(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((pid, id)): Path<(Uuid, Uuid)>,
) -> Api {
    let rows = sqlx::query_scalar(
        "SELECT jsonb_build_object('revision',d.revision,'reviews',ARRAY(
           SELECT to_jsonb(v) FROM (
             SELECT r.id,r.conversation_id,s.document_id,s.revision,s.number,s.title,r.feature_id,s.feature_ref,r.created_at,r.status,
                    r.answer<>'' AS answered
             FROM spec_reviews s JOIN runs r ON r.id=s.run_id
             JOIN conversations c ON c.id=r.conversation_id
             WHERE s.document_id=d.id AND c.project_id=d.project_id AND c.owner_login=m.login
             ORDER BY r.created_at DESC,r.id DESC LIMIT 50
           ) v))
         FROM documents d JOIN members m USING(project_id)
         WHERE d.project_id=$1 AND d.id=$2 AND m.login=$3",
    )
    .bind(pid)
    .bind(id)
    .bind(login)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(rows))
}

async fn review(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path((pid, run)): Path<(Uuid, Uuid)>,
) -> Api {
    let row = sqlx::query_scalar(
        "SELECT to_jsonb(v) FROM (
            SELECT r.id,r.conversation_id,s.document_id,s.revision,s.number,s.title,r.feature_id,s.feature_ref,r.created_at,r.status,
                   r.answer<>'' AS answered,s.body,d.revision AS current_revision,r.answer
            FROM spec_reviews s JOIN runs r ON r.id=s.run_id
            JOIN conversations c ON c.id=r.conversation_id
            JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
            LEFT JOIN documents d ON d.id=s.document_id AND d.project_id=c.project_id
            WHERE c.project_id=$1 AND r.id=$2 AND c.owner_login=$3
        ) v",
    )
    .bind(pid)
    .bind(run)
    .bind(login)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(row))
}
