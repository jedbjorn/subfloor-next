//! A clean slate after a v1 import, for decisions and for flags. Decisions go
//! while nobody has touched them here: dismissing them would leave them to be
//! read as earlier rulings, and count as this person turning them down. Flags
//! all go, touched or not, but for the ones the owner names. The ledger keeps
//! the v1 numbers, so a newer export knows them and leaves them out.
use super::{
    Tx, confirmation,
    storage::{self, Receipt, failed},
};
use crate::{Api, bad, conflict};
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

/// The locked project and its import.
async fn imported(tx: &mut Tx<'_>, pid: Uuid) -> Api<(Value, Receipt)> {
    let project = storage::target(tx, pid).await?.project;
    let saved = storage::latest(tx, pid)
        .await?
        .filter(|r| !r.undone)
        .ok_or_else(|| conflict("This project has no import from v1."))?;
    Ok((project, saved))
}

/// The removed ones' v1 numbers with a doc for their long text. Docs stay.
async fn documents(tx: &mut Tx<'_>, pid: Uuid, kind: &str, sources: &[i64]) -> Api<Vec<i64>> {
    Ok(sqlx::query_scalar(
        "SELECT n FROM unnest($2::bigint[]) n WHERE EXISTS(SELECT FROM documents d
            WHERE d.project_id=$1 AND NOT d.retired
              AND (d.title='V1 '||$3||' #'||n OR d.title LIKE 'V1 '||$3||' #'||n||' %')) ORDER BY n",
    )
    .bind(pid)
    .bind(sources)
    .bind(kind)
    .fetch_all(&mut **tx)
    .await?)
}

/// Keep the v1 numbers without a number here. An import that could be undone
/// still can, without the removed ones.
async fn forget(
    tx: &mut Tx<'_>,
    pid: Uuid,
    saved: &Receipt,
    kind: &str,
    sources: &[i64],
) -> Api<()> {
    sqlx::query("DELETE FROM legacy_numbers WHERE import_id=$1 AND kind=$2 AND source_id=ANY($3)")
        .bind(saved.id)
        .bind(kind)
        .bind(sources)
        .execute(&mut **tx)
        .await?;
    if saved.can_undo {
        storage::sign(tx, pid, saved.id).await?;
    }
    Ok(())
}

/// Preview (no token) or remove (the preview's token) inside the caller's
/// transaction. Reports whether anything was removed.
pub(super) async fn decisions(
    tx: &mut Tx<'_>,
    pid: Uuid,
    confirmed: Option<&str>,
) -> Api<(Value, bool)> {
    let (project, saved) = imported(tx, pid).await?;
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
    let documents = documents(tx, pid, "decision", &sources).await?;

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
        forget(tx, pid, &saved, "decision", &sources).await?;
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

#[derive(sqlx::FromRow)]
struct Flag {
    id: Uuid,
    source_id: i64,
    number: i32,
    resolved: bool,
    revision: i32,
    touched: bool,
}

// A change here is credited to its person. One from a newer export is not,
// and leaves a digest; a flag changed before changes were credited has neither.
const FLAGS: &str = "SELECT f.id,l.source_id,n.number,f.resolved,f.revision,
        n.changed_at IS NOT NULL OR (f.revision>1 AND l.digest IS NULL) AS touched
     FROM legacy_items l JOIN flags f ON f.id=l.id AND f.project_id=$1
     JOIN flag_numbers n ON n.flag_id=f.id
     WHERE l.import_id=$2 AND l.kind='flag' ORDER BY l.source_id FOR UPDATE OF f";

/// The same for every imported flag, open or resolved, but for the numbers in
/// `keep`. What a delivery raised is Next's own, so no delivery holds one.
pub(super) async fn flags(
    tx: &mut Tx<'_>,
    pid: Uuid,
    mut keep: Vec<i32>,
    confirmed: Option<&str>,
) -> Api<(Value, bool)> {
    let (project, saved) = imported(tx, pid).await?;
    keep.sort_unstable();
    keep.dedup();
    let kept: Vec<(i32, Value)> = sqlx::query_as(
        "SELECT n.number,jsonb_build_object('number',n.number,'title',f.title,'resolved',f.resolved)
         FROM flags f JOIN flag_numbers n ON n.flag_id=f.id
         WHERE f.project_id=$1 AND n.number=ANY($2) ORDER BY n.number",
    )
    .bind(pid)
    .bind(&keep)
    .fetch_all(&mut **tx)
    .await?;
    let unknown: Vec<String> = keep
        .iter()
        .filter(|n| !kept.iter().any(|k| k.0 == **n))
        .map(|n| format!("#{n}"))
        .collect();
    if !unknown.is_empty() {
        return Err(bad(&format!(
            "This project has no flag {}. Nothing was removed.",
            unknown.join(", ")
        )));
    }
    let mut found: Vec<Flag> = sqlx::query_as(FLAGS)
        .bind(pid)
        .bind(saved.id)
        .fetch_all(&mut **tx)
        .await?;
    let all: i64 = sqlx::query_scalar("SELECT count(*) FROM flags WHERE project_id=$1")
        .bind(pid)
        .fetch_one(&mut **tx)
        .await?;
    let own = all - found.len() as i64;
    found.retain(|f| keep.binary_search(&f.number).is_err());
    let ids: Vec<Uuid> = found.iter().map(|f| f.id).collect();
    let sources: Vec<i64> = found.iter().map(|f| f.source_id).collect();
    let documents = documents(tx, pid, "flag", &sources).await?;
    // Work under way was told of its feature's open flags when it started. It
    // holds nothing of them, so it goes on.
    let active: Vec<Value> = sqlx::query_scalar(
        "SELECT feature_reference($1,f.id)-'id' FROM features f WHERE f.project_id=$1
           AND EXISTS(SELECT FROM runs r WHERE r.feature_id=f.id AND r.status IN ('queued','running'))
           AND EXISTS(SELECT FROM flags g WHERE g.project_id=$1 AND g.feature_id=f.id AND g.id=ANY($2) AND NOT g.resolved)
         ORDER BY f.updated_at DESC,f.id",
    )
    .bind(pid)
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;

    // The token stands for exactly these flags as they read now, and for the
    // ones named to stay.
    let list = serde_json::to_vec(&(
        &keep,
        found.iter().map(|f| (f.id, f.revision)).collect::<Vec<_>>(),
    ))
    .unwrap();
    let token = confirmation(
        format!("clear flags {}", saved.id).as_bytes(),
        &format!("{:x}", Sha256::digest(list)),
        false,
    );
    if confirmed.is_some_and(|t| t != token) {
        return Err(conflict(
            "The project's flags or the ones to keep changed. Preview again before removing them.",
        ));
    }
    let removing = confirmed.is_some() && !ids.is_empty();
    if removing {
        let gone = sqlx::query("DELETE FROM flags WHERE project_id=$1 AND id=ANY($2)")
            .bind(pid)
            .bind(&ids)
            .execute(&mut **tx)
            .await
            .map_err(failed)?;
        if gone.rows_affected() != ids.len() as u64 {
            return Err(conflict(
                "Could not remove every flag. No changes were committed.",
            ));
        }
        // Flags are part of the plan a launch is confirmed against.
        storage::bump(tx, pid).await?;
        forget(tx, pid, &saved, "flag", &sources).await?;
    }
    let resolved = found.iter().filter(|f| f.resolved).count();
    Ok((
        json!({
            "state":if confirmed.is_some() {"removed"} else {"preview"},
            "project":project,
            "open":found.len()-resolved,"resolved":resolved,
            "touched":found.iter().filter(|f| f.touched).count(),
            "keep":kept.into_iter().map(|k| k.1).collect::<Vec<_>>(),"own":own,
            "active":active,
            "documents":documents,
            "token":(confirmed.is_none() && !ids.is_empty()).then_some(token),
        }),
        removing,
    ))
}
