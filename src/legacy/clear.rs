//! A clean slate for decisions: remove the ones a v1 import brought that
//! nobody has touched here. Dismissing them would leave them to be read as
//! earlier rulings, and count as this person turning them down. The ledger
//! keeps their v1 numbers, so a newer export knows them and leaves them out.
use super::{
    Tx, confirmation,
    storage::{self, failed},
};
use crate::{Api, conflict};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

// Still as an import or a later update left it. One that was accepted, retired
// or filed here stays, and so does one that something else refers to: a
// decision that replaces it, or a submission, which Jev's history is made of.
// The link an update adds to a replacement is the import's own.
const UNTOUCHED: &str =
    "SELECT d.id,l.source_id,d.status='superseded',l.details->>'linked_feature_id' IS NOT NULL
     FROM legacy_items l JOIN decisions d ON d.id=l.id AND d.project_id=$1
     WHERE l.import_id=$2 AND l.kind='decision'
       AND d.status IN ('proposed','superseded') AND d.status=l.details->>'status'
       AND d.accepted_by IS NULL AND d.stream_id IS NULL AND NOT d.later AND d.later_changed IS NULL
       AND NOT EXISTS(SELECT FROM feature_decisions f WHERE f.decision_id=d.id)
       AND NOT EXISTS(SELECT FROM decisions o WHERE o.supersedes=d.id)
       AND NOT EXISTS(SELECT FROM decision_retires r WHERE d.id IN (r.decision_id,r.retires))
       AND NOT EXISTS(SELECT FROM decision_submissions s WHERE d.id IN (s.decision_id,s.refers_to))
       AND NOT EXISTS(SELECT FROM decision_links k WHERE k.decision_id=d.id AND NOT (k.linked
           AND EXISTS(SELECT FROM legacy_items f WHERE f.import_id=l.import_id AND f.kind='feature' AND f.id=k.feature_id
               AND f.source_id=(l.details->>'linked_feature_id')::bigint)))
     ORDER BY l.source_id FOR UPDATE OF d";

/// Preview (no token) or remove (the preview's token) inside the caller's
/// transaction. Reports whether anything was removed.
pub(super) async fn decisions(
    tx: &mut Tx<'_>,
    pid: Uuid,
    confirmed: Option<&str>,
) -> Api<(Value, bool)> {
    let project = storage::target(tx, pid).await?.project;
    let saved = storage::latest(tx, pid)
        .await?
        .filter(|r| !r.undone)
        .ok_or_else(|| conflict("This project has no import from v1."))?;
    let found: Vec<(Uuid, i64, bool, bool)> = sqlx::query_as(UNTOUCHED)
        .bind(pid)
        .bind(saved.id)
        .fetch_all(&mut **tx)
        .await?;
    let ids: Vec<Uuid> = found.iter().map(|d| d.0).collect();
    let sources: Vec<i64> = found.iter().map(|d| d.1).collect();
    let (kept, own) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT count(*) FILTER (WHERE l.id IS NOT NULL),count(*) FILTER (WHERE l.id IS NULL)
         FROM decisions d LEFT JOIN legacy_items l ON l.import_id=$2 AND l.kind='decision' AND l.id=d.id
         WHERE d.project_id=$1 AND d.id<>ALL($3)",
    )
    .bind(pid)
    .bind(saved.id)
    .bind(&ids)
    .fetch_one(&mut **tx)
    .await?;
    // Docs stay, also those that hold a decision too long for one record.
    let documents: Vec<i64> = sqlx::query_scalar(
        "SELECT n FROM unnest($2::bigint[]) n WHERE EXISTS(SELECT FROM documents d
            WHERE d.project_id=$1 AND NOT d.retired
              AND (d.title='V1 decision #'||n OR d.title LIKE 'V1 decision #'||n||' (part %')) ORDER BY n",
    )
    .bind(pid)
    .bind(&sources)
    .fetch_all(&mut **tx)
    .await?;

    // The token stands for exactly these decisions.
    let mut list = Sha256::new();
    ids.iter().for_each(|id| list.update(id));
    let token = confirmation(
        format!("clear decisions {}", saved.id).as_bytes(),
        &format!("{:x}", list.finalize()),
        false,
    );
    if confirmed.is_some_and(|t| t != token) {
        return Err(conflict(
            "The project's decisions changed. Preview again before removing them.",
        ));
    }
    let removing = confirmed.is_some() && !ids.is_empty();
    if removing {
        let gone = sqlx::query("DELETE FROM decisions WHERE project_id=$1 AND id=ANY($2)")
            .bind(pid)
            .bind(&ids)
            .execute(&mut **tx)
            .await
            .map_err(failed)?;
        if gone.rows_affected() != ids.len() as u64 {
            return Err(conflict(
                "Could not remove every decision. No changes were committed.",
            ));
        }
        sqlx::query("DELETE FROM legacy_numbers WHERE import_id=$1 AND kind='decision' AND source_id=ANY($2)")
            .bind(saved.id)
            .bind(&sources)
            .execute(&mut **tx)
            .await?;
        // An import that could be undone still can, without them.
        if saved.can_undo {
            storage::sign(tx, pid, saved.id).await?;
        }
    }
    let superseded = found.iter().filter(|d| d.2).count();
    Ok((
        json!({
            "state":if confirmed.is_some() {"removed"} else {"preview"},
            "project":project,
            "proposed":found.len()-superseded,"superseded":superseded,
            "kept":kept,"own":own,
            "linked":found.iter().filter(|d| d.3).count(),
            "documents":documents,
            "token":(confirmed.is_none() && !ids.is_empty()).then_some(token),
        }),
        removing,
    ))
}
