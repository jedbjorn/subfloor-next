//! Shared records from a guarded delivery. The caller locks the project, run
//! and membership and commits the private receipt in this same transaction.
//! Only explicit public fields from review, verification and PLN cross into the plan.
use crate::changes::What;
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use std::collections::HashMap;
use uuid::Uuid;

type Tx<'a> = Transaction<'a, Postgres>;

pub(crate) async fn scope(tx: &mut Tx<'_>, run: Uuid, role: &str) -> Result<(Uuid, Option<Uuid>)> {
    let (project, feature, login) = sqlx::query_as::<_, (_, _, String)>(
        // A live drive has no card: what it finds is about the release.
        "SELECT c.project_id,r.feature_id,c.owner_login FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 AND (r.delivery IS NOT NULL OR r.live_drive IS NOT NULL)",
    )
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    crate::teammates::acting(tx, &login, Some(role)).await?;
    Ok((project, feature))
}

pub(crate) async fn changed(tx: &mut Tx<'_>, project: Uuid) -> Result<()> {
    sqlx::query("UPDATE projects SET plan_revision=plan_revision+1 WHERE id=$1")
        .bind(project)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// What a card holds, in bytes.
pub(crate) const CARD: usize = 16 * 1024;
const MORE: &str = "\n\n… The spec has the rest.";

/// Criteria as a card holds them. The spec has them whole. They come out of
/// JSON, where an escaped vault value was not seen yet.
fn on_card(text: &str) -> String {
    let text = crate::vault::scrub::scrub(text);
    if text.len() <= CARD {
        return text.into_owned();
    }
    let kept = &text[..text.floor_char_boundary(CARD - MORE.len())];
    format!("{}{MORE}", kept.trim_end())
}

/// Save the acceptance criteria PLN wrote on the work's card. What a person
/// saved there meanwhile stays.
pub(crate) async fn criteria(app: &crate::App, run: Uuid, text: &str) -> Result<()> {
    let mut tx = app.db.begin().await?;
    let (project, feature) = scope(&mut tx, run, "PLN").await?;
    let saved = sqlx::query(
        "UPDATE features SET criteria=$2,revision=revision+1,updated_at=now()
         WHERE id=$1 AND btrim(criteria)=''",
    )
    .bind(feature)
    .bind(on_card(text))
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() > 0 {
        changed(&mut tx, project).await?;
        tx.commit().await?;
        app.changed_in(What::project(project));
    }
    Ok(())
}

/// One issue under the same title, however it is spaced or capitalized.
pub(crate) fn title_key(title: &str) -> String {
    let words: Vec<_> = title.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

pub(crate) async fn flags(
    tx: &mut Tx<'_>,
    run: Uuid,
    items: &[(String, String)],
) -> Result<Vec<Uuid>> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    let (project, feature) = scope(tx, run, "REV").await?;
    let mut known: HashMap<String, Uuid> = sqlx::query_as::<_, (String, Uuid)>(
        "SELECT title_key,flag_id FROM delivery_flags WHERE run_id=$1",
    )
    .bind(run)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    let mut changes = false;
    let mut ids = Vec::new();
    for (title, body) in items {
        // Checkers reuse the issue title across rounds. Keep the first published
        // details and any subsequent human edits, including resolution; what a
        // later round says anew goes below them.
        let key = title_key(title);
        let id = if let Some(id) = known.get(&key) {
            changes |= add(tx, *id, body).await?;
            *id
        } else {
            let id = sqlx::query_scalar(
                "WITH raised AS (
                    INSERT INTO flags(project_id,feature_id,title,body,priority) VALUES($1,$2,$3,$4,'low')
                    RETURNING id
                ) INSERT INTO delivery_flags(run_id,title_key,flag_id)
                SELECT $5,$6,id FROM raised RETURNING flag_id",
            )
            .bind(project)
            .bind(feature)
            .bind(title.trim())
            .bind(body)
            .bind(run)
            .bind(&key)
            .fetch_one(&mut **tx)
            .await?;
            known.insert(key, id);
            changes = true;
            id
        };
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if changes {
        changed(tx, project).await?;
    }
    Ok(ids)
}

/// Put this on a flag that is there, unless it says so already.
async fn add(tx: &mut Tx<'_>, flag: Uuid, text: &str) -> Result<bool> {
    let added = sqlx::query(
        "UPDATE flags SET body=ltrim(rtrim(body)||E'\n\n'||btrim($2),E'\n'),revision=revision+1,updated_at=now()
         WHERE id=$1 AND btrim($2)<>'' AND strpos(body,btrim($2))=0",
    )
    .bind(flag)
    .bind(text)
    .execute(&mut **tx)
    .await?;
    Ok(added.rows_affected() > 0)
}

/// The flag for a test that fails without the work's doing. One that is open
/// under the same title gets what is new.
pub(crate) async fn failing(tx: &mut Tx<'_>, run: Uuid, title: &str, why: &str) -> Result<Uuid> {
    let (project, feature) = scope(tx, run, "REV").await?;
    let open: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM flags WHERE project_id=$1 AND NOT resolved AND lower(title)=lower($2)
         ORDER BY updated_at DESC LIMIT 1",
    )
    .bind(project)
    .bind(title.trim())
    .fetch_optional(&mut **tx)
    .await?;
    let id = if let Some(id) = open {
        if add(tx, id, why).await? {
            changed(tx, project).await?;
        }
        id
    } else {
        let id = sqlx::query_scalar(
            "INSERT INTO flags(project_id,feature_id,title,body) VALUES($1,$2,$3,$4) RETURNING id",
        )
        .bind(project)
        .bind(feature)
        .bind(title.trim())
        .bind(why.trim())
        .fetch_one(&mut **tx)
        .await?;
        changed(tx, project).await?;
        id
    };
    sqlx::query(
        "INSERT INTO delivery_flags(run_id,title_key,flag_id) VALUES($1,$2,$3) ON CONFLICT DO NOTHING",
    )
    .bind(run)
    .bind(title_key(title))
    .bind(id)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// Move the delivery's card, credited and receipted like a move an agent
/// makes with its records tool. Returns where the card stood.
pub(crate) async fn move_card(
    tx: &mut Tx<'_>,
    run: Uuid,
    role: &str,
    feature: Uuid,
    to: &str,
) -> Result<Option<String>> {
    let (project, _) = scope(tx, run, role).await?;
    let from = crate::planning::move_feature(tx, project, feature, to).await?;
    if let Some(from) = &from {
        sqlx::query(
            "INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,number,title,detail)
             SELECT $1,f.project_id,$3,'feature',f.id,'moved',n.number,f.title,$4
             FROM features f LEFT JOIN feature_numbers n ON n.feature_id=f.id WHERE f.id=$2",
        )
        .bind(run)
        .bind(feature)
        .bind(role)
        .bind(format!("from {from} to {to}"))
        .execute(&mut **tx)
        .await?;
    }
    Ok(from)
}

pub(crate) fn title<'a>(body: &'a str, fallback: &'a str) -> &'a str {
    // Use the public heading or a short lead sentence. Never use the chat title.
    let first = body.trim_start().lines().next().unwrap_or_default();
    let heading = if first.starts_with('#') {
        first.trim_start_matches('#').trim()
    } else {
        first
            .split_once(". ")
            .map_or(first, |(lead, _)| lead)
            .trim()
    };
    if heading.is_empty() || (!first.starts_with('#') && heading.len() > 100) {
        return fallback;
    }
    &heading[..heading.floor_char_boundary(240)]
}

pub(crate) async fn conclude(tx: &mut Tx<'_>, run: Uuid, spec: &str, docs: &str) -> Result<Value> {
    if let Some(ids) = sqlx::query_scalar(
        "SELECT jsonb_build_object('spec_id',spec_id,'doc_id',doc_id)
         FROM delivery_documents WHERE run_id=$1",
    )
    .bind(run)
    .fetch_optional(&mut **tx)
    .await?
    {
        return Ok(ids);
    }
    ensure!(!spec.trim().is_empty(), "Missing the spec.");
    let (project, feature) = scope(tx, run, "PLN").await?;
    // Freeze the exact governing PLN text, never an operator's draft. Insert
    // both records and the private links without touching roadmap status. A
    // mini-sprint has no guide.
    let (spec_id, doc_id): (Uuid, Option<Uuid>) = sqlx::query_as(
        "WITH frozen AS (
            INSERT INTO documents(project_id,feature_id,title,body,kind,frozen)
            VALUES($1,$2,$3,$4,'spec',true) RETURNING id
        ), guide AS (
            INSERT INTO documents(project_id,feature_id,title,body,kind)
            SELECT $1,$2,$5,$6,'doc' WHERE btrim($6)<>'' RETURNING id
        ) INSERT INTO delivery_documents(run_id,spec_id,doc_id)
        SELECT $7,frozen.id,guide.id FROM frozen LEFT JOIN guide ON true RETURNING spec_id,doc_id",
    )
    .bind(project)
    .bind(feature)
    .bind(title(spec, "Specification"))
    .bind(spec)
    .bind(title(docs, "How it works"))
    .bind(docs)
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    changed(tx, project).await?;
    Ok(json!({"spec_id":spec_id, "doc_id":doc_id}))
}

#[test]
fn long_criteria_reach_the_card_cut() {
    assert_eq!(on_card("Adds up."), "Adds up.");
    let card = on_card(&"é".repeat(CARD));
    assert!(card.len() <= CARD && card.ends_with(MORE));
}
