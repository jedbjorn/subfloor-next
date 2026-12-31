//! All work for one project is done under the project and owner locks used
//! by planning, sharing and run submission. No database staging copies.
use super::{Rows, Tx};
use crate::{Api, ApiError, conflict, denied};
use axum::http::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use uuid::Uuid;

pub(super) struct Target {
    pub project: Value,
    pub stamp: Vec<u8>,
}

// Query the dependent tables *after* obtaining the lock. A transaction which
// committed while we waited must be visible to the eligibility checks.
pub(super) async fn target(tx: &mut Tx<'_>, pid: Uuid) -> Api<Target> {
    let (project, stamp) = sqlx::query_as::<_, (Value, Vec<u8>)>(
        "SELECT jsonb_build_object('id',p.id,'name',p.name,'path',p.path),
             sha256(convert_to(jsonb_build_array(p,p.xmin,m.xmin)::text,'UTF8'))
         FROM projects p JOIN members m ON m.project_id=p.id
         WHERE p.id=$1 AND m.login='local' AND m.role='admin'
         FOR UPDATE OF p FOR SHARE OF m",
    )
    .bind(pid)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(denied)?;
    Ok(Target { project, stamp })
}

// The project's ADM chat may guide the owner through the transfer itself.
// Work chats, their jobs and collaborators may not precede it.
pub(super) async fn personal(tx: &mut Tx<'_>, pid: Uuid) -> Api<bool> {
    Ok(sqlx::query_scalar(
        "WITH setup AS (SELECT r.id FROM runs r JOIN conversations c ON c.id=r.conversation_id
                        WHERE c.project_id=$1 AND c.role='ADM')
         SELECT NOT EXISTS(SELECT FROM members WHERE project_id=$1 AND login<>'local')
           AND NOT EXISTS(SELECT FROM project_invitations WHERE project_id=$1)
           AND NOT EXISTS(SELECT FROM project_skills s WHERE project_id=$1
                          AND NOT EXISTS(SELECT FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id
                              WHERE l.id=s.id AND l.kind='skill' AND i.undone_at IS NULL))
           AND NOT EXISTS(SELECT FROM conversations WHERE project_id=$1 AND role IS DISTINCT FROM 'ADM')
           AND NOT EXISTS(SELECT FROM run_requests WHERE project_id=$1
                          AND (run_id IS NULL OR run_id NOT IN (SELECT id FROM setup)))
           AND NOT EXISTS(SELECT FROM background_jobs WHERE project_id=$1
                          AND (source_run IS NULL OR source_run NOT IN (SELECT id FROM setup)))",
    )
    .bind(pid)
    .fetch_one(&mut **tx)
    .await?)
}

pub(super) async fn clean(tx: &mut Tx<'_>, pid: Uuid) -> Api<()> {
    if !personal(tx, pid).await?
        || !sqlx::query_scalar::<_, bool>(
            "SELECT NOT EXISTS(SELECT FROM streams WHERE project_id=$1)
           AND NOT EXISTS(SELECT FROM features WHERE project_id=$1)
           AND NOT EXISTS(SELECT FROM documents WHERE project_id=$1)
           AND NOT EXISTS(SELECT FROM flags WHERE project_id=$1)
           AND NOT EXISTS(SELECT FROM decisions WHERE project_id=$1)",
        )
        .bind(pid)
        .fetch_one(&mut **tx)
        .await?
    {
        return Err(conflict(
            "Import needs an empty personal project without invitations, collaborators, work chats, jobs, skills or planning records.",
        ));
    }
    Ok(())
}

// The only identifiers used in generated SQL come from this fixed list.
// Insertion order respects foreign keys. Undo uses the reverse order.
struct Table<'a> {
    name: &'static str,
    fields: &'static str,
    rows: &'a [Value],
    key: &'static str,
}
impl Table<'_> {
    fn link(&self) -> bool {
        self.key != "id"
    }
    fn scope(&self) -> &'static str {
        if self.link() {
            "feature_id IN (SELECT id FROM features WHERE project_id=$1)"
        } else {
            "project_id=$1"
        }
    }
}
impl Rows {
    fn tables(&self) -> [Table<'_>; 8] {
        [
            Table {
                name: "streams",
                fields: "id,name,purpose,parent_id",
                rows: &self.streams,
                key: "id",
            },
            Table {
                name: "features",
                fields: "id,stream_id,title,summary,criteria,status,revision",
                rows: &self.features,
                key: "id",
            },
            Table {
                name: "decisions",
                fields: "id,author,accepted_by,body,status,supersedes",
                rows: &self.decisions,
                key: "id",
            },
            Table {
                name: "documents",
                fields: "id,feature_id,title,body,kind,revision,retired,frozen",
                rows: &self.documents,
                key: "id",
            },
            Table {
                name: "flags",
                fields: "id,feature_id,title,body,resolved,revision,priority",
                rows: &self.flags,
                key: "id",
            },
            Table {
                name: "project_skills",
                fields: "id,name,description,body,trigger,enabled,everyone,revision",
                rows: &self.skills,
                key: "id",
            },
            Table {
                name: "feature_blockers",
                fields: "feature_id,blocker_id",
                rows: &self.blockers,
                key: "feature_id,blocker_id",
            },
            Table {
                name: "feature_decisions",
                fields: "feature_id,decision_id",
                rows: &self.links,
                key: "feature_id,decision_id",
            },
        ]
    }
}

// PostgreSQL error detail can contain imported text. Return a fixed error.
pub(super) fn failed(_: sqlx::Error) -> ApiError {
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not save all v1 records. No import changes were committed.".into(),
    )
}
fn mismatch() -> ApiError {
    conflict("Imported records or links failed verification. No changes were committed.")
}

pub(super) async fn bump(tx: &mut Tx<'_>, pid: Uuid) -> Api<()> {
    sqlx::query("UPDATE projects SET plan_revision=plan_revision+1 WHERE id=$1")
        .bind(pid)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

// Independently read every stored field and link. A row count alone cannot
// catch an altered body or a swapped UUID. Record a digest, including xmin
// and timestamps, for later undo without retaining a second copy of the data.
async fn fingerprint(
    tx: &mut Tx<'_>,
    pid: Uuid,
    stamp: &[u8],
    rows: &Rows,
    verify: bool,
) -> Api<Vec<u8>> {
    let mut digest = Sha256::new();
    digest.update(stamp);
    serde_json::to_writer(&mut digest, &(&rows.summary, &rows.items)).unwrap();
    for t in rows.tables() {
        // An import files no decision under a stream or for later. Read
        // without the empty columns, rows match, and imports from before
        // them can still be undone.
        let row = if t.name == "decisions" {
            "CASE WHEN stream_id IS NULL AND NOT later AND later_changed IS NULL AND NOT memory AND NOT positive AND NOT rejected
                    AND read_as IS NULL AND NOT by_hand AND revision=1 AND retired_why IS NULL AND replaced_by IS NULL
                    AND made_on IS NULL AND distil IS NULL AND distilled_from IS NULL
                THEN to_jsonb(t)-ARRAY['stream_id','later','later_changed','memory','memory_feature','impact','deferred','feedback_at','sources','positive','rejected',
                    'read_as','by_hand','revision','retired_why','replaced_by','retired_at','made_on',
                    'distil','distil_from','distil_why','distilled_from'] ELSE to_jsonb(t) END"
        } else if t.name == "flags" {
            // The same for a flag of ordinary priority, and for one nobody filed.
            "to_jsonb(t)-CASE WHEN priority='medium' THEN ARRAY['priority'] ELSE '{}' END
                -CASE WHEN stream_id IS NULL AND next_up='agent' AND reported IS NULL
                    THEN ARRAY['stream_id','next_up','reported'] ELSE '{}' END"
        } else if t.name == "project_skills" {
            // And for a skill for every role.
            "CASE WHEN roles='{}' THEN to_jsonb(t)-'roles' ELSE to_jsonb(t) END"
        } else {
            "to_jsonb(t)"
        };
        let sql = format!(
            "SELECT {row},xmin::text FROM {} t WHERE {} ORDER BY {} FOR UPDATE",
            t.name,
            t.scope(),
            t.key
        );
        let found = sqlx::query_as::<_, (Value, String)>(&sql)
            .bind(pid)
            .fetch_all(&mut **tx)
            .await?;
        // Left out while empty: an import from before skills can still be undone.
        if t.name != "project_skills" || !found.is_empty() {
            digest.update(t.name);
            serde_json::to_writer(&mut digest, &found).unwrap();
        }
        if verify {
            let mut expected: HashSet<_> = t.rows.iter().collect();
            for (mut row, _) in found {
                let fields = row.as_object_mut().unwrap();
                fields.remove("project_id");
                fields.remove("updated_at");
                fields.remove("created_at");
                if t.name == "flags" {
                    fields.entry("priority").or_insert_with(|| json!("medium"));
                }
                if !expected.remove(&row) {
                    return Err(mismatch());
                }
            }
            if !expected.is_empty() {
                return Err(mismatch());
            }
        }
    }
    Ok(digest.finalize().to_vec())
}

pub(super) async fn insert(tx: &mut Tx<'_>, pid: Uuid, rows: &Rows) -> Api<()> {
    for t in rows.tables() {
        if t.rows.is_empty() {
            continue;
        }
        let (column, param) = if t.link() {
            ("", "")
        } else {
            ("project_id,", "$2,")
        };
        let sql = format!(
            "INSERT INTO {name}({column}{fields})
             SELECT {param}{fields} FROM jsonb_populate_recordset(NULL::{name},$1)",
            name = t.name,
            fields = t.fields
        );
        let mut query = sqlx::query(&sql).bind(sqlx::types::Json(t.rows));
        if !t.link() {
            query = query.bind(pid);
        }
        query.execute(&mut **tx).await.map_err(failed)?;
    }
    Ok(())
}

/// Write the ledger's items with their hashes, new ones with their numbers.
pub(super) async fn record(
    tx: &mut Tx<'_>,
    import: Uuid,
    items: &[Value],
    digests: &[String],
) -> Api<()> {
    // What an earlier top-up kept or added is history once a newer one ran.
    sqlx::query("UPDATE legacy_items SET details=details-'outcome' WHERE import_id=$1 AND details ? 'outcome'")
        .bind(import)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO legacy_items(import_id,kind,source_id,id,details,digest)
         SELECT $1,v->>'kind',(v->>'source_id')::bigint,(v->>'id')::uuid,v-'kind'-'source_id'-'id',digest
         FROM ROWS FROM(jsonb_array_elements($2),unnest($3::text[])) AS t(v,digest)
         ON CONFLICT (import_id,kind,source_id) DO UPDATE
            SET id=excluded.id,details=excluded.details,digest=excluded.digest",
    )
    .bind(import)
    .bind(sqlx::types::Json(items))
    .bind(digests)
    .execute(&mut **tx)
    .await
    .map_err(failed)?;
    // A skill has no number, and neither has a decision or flag removed here.
    sqlx::query(
        "INSERT INTO legacy_numbers SELECT * FROM legacy_number_sources
         WHERE import_id=$1 AND (number IS NOT NULL OR kind NOT IN ('skill','decision','flag')) ON CONFLICT DO NOTHING",
    )
    .bind(import)
    .execute(&mut **tx)
    .await
    .map_err(failed)?;
    Ok(())
}

/// Close a top-up: the receipt now describes the newer file. An import that
/// could still be undone still can, with what the top-up brought.
pub(super) async fn renew(
    tx: &mut Tx<'_>,
    pid: Uuid,
    saved: &Receipt,
    mut summary: Value,
    token: &str,
) -> Api<Value> {
    bump(tx, pid).await?;
    summary["topup"]["at"] = sqlx::query_scalar("SELECT to_jsonb(clock_timestamp())")
        .fetch_one(&mut **tx)
        .await?;
    sqlx::query("UPDATE legacy_imports SET token=$2,summary=$3 WHERE id=$1")
        .bind(saved.id)
        .bind(token)
        .bind(&summary)
        .execute(&mut **tx)
        .await?;
    if saved.can_undo {
        sign(tx, pid, saved.id).await?;
    }
    Ok(latest(tx, pid).await?.ok_or_else(mismatch)?.report())
}

/// Take the project as it is now for what undo expects to find.
pub(super) async fn sign(tx: &mut Tx<'_>, pid: Uuid, import: Uuid) -> Api<()> {
    let now = latest(tx, pid).await?.ok_or_else(mismatch)?;
    let stamp = target(tx, pid).await?.stamp;
    let signature = fingerprint(tx, pid, &stamp, &now.rows, false).await?;
    sqlx::query("UPDATE legacy_imports SET project_stamp=$2,fingerprint=$3 WHERE id=$1")
        .bind(import)
        .bind(stamp)
        .bind(signature)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

pub(super) async fn save(tx: &mut Tx<'_>, pid: Uuid, rows: &Rows, token: &str) -> Api<Value> {
    insert(tx, pid, rows).await?;
    bump(tx, pid).await?;
    let stamp = target(tx, pid).await?.stamp;
    let signature = fingerprint(tx, pid, &stamp, rows, true).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO legacy_imports(project_id,token,summary,project_stamp,fingerprint)
         VALUES($1,$2,$3,$4,$5) RETURNING id",
    )
    .bind(pid)
    .bind(token)
    .bind(&rows.summary)
    .bind(stamp)
    .bind(signature)
    .fetch_one(&mut **tx)
    .await
    .map_err(failed)?;
    record(tx, id, &rows.items, &super::topup::digests(rows)).await?;
    let saved = latest(tx, pid).await?.ok_or_else(mismatch)?;
    if saved.id != id
        || saved.token != token
        || !saved.can_undo
        || saved.rows.summary != rows.summary
        || saved.rows.items != rows.items
    {
        return Err(mismatch());
    }
    Ok(saved.report())
}

pub(super) struct Receipt {
    pub id: Uuid,
    pub token: String,
    pub rows: Rows,
    pub undone: bool,
    pub can_undo: bool,
    times: Value,
    labels: Vec<(Option<i32>, Option<String>)>,
}
impl Receipt {
    /// Where its records are now. Checklists are matched by their tasks.
    pub fn known(&self) -> super::format::Known {
        let items = self.rows.items.iter().filter(|i| i["kind"] != "task");
        items
            .filter_map(|i| {
                let id = i["id"].as_str()?.parse().ok()?;
                Some((
                    (i["kind"].as_str()?.to_owned(), i["source_id"].as_i64()?),
                    id,
                ))
            })
            .collect()
    }
    pub fn report(mut self) -> Value {
        // Keep the receipt fingerprint on the original v1 metadata. A live
        // ruling's display name is read through the authorized project only,
        // never copied to the ledger or retained once the import is undone.
        // A flag removed here is not named either.
        for (item, (number, title)) in self.rows.items.iter_mut().zip(self.labels) {
            if item["kind"] == "decision" {
                item["title"] = json!(title.as_deref().unwrap_or("Name unavailable"));
            }
            if item["kind"] == "flag" && number.is_none() && !self.undone {
                item["title"] = json!("Removed in Next");
            }
            if let Some(number) = number {
                item["next"] = json!({"number":number,"title":title});
                if item["kind"] == "document" || item["kind"] == "task" {
                    // A v1 document and a generated task checklist both
                    // start at revision 1, independently of source sequence.
                    item["next"]["revision"] = json!(1);
                }
            }
        }
        let mut report = self.rows.summary;
        report["id"] = Value::from(self.id.to_string());
        report["state"] = Value::from(if self.undone { "undone" } else { "imported" });
        report["imported_at"] = self.times["imported_at"].clone();
        report["undone_at"] = self.times["undone_at"].clone();
        report["can_undo"] = Value::from(self.can_undo);
        report["items"] = Value::Array(self.rows.items);
        report
    }
}

pub(super) async fn latest(tx: &mut Tx<'_>, pid: Uuid) -> Api<Option<Receipt>> {
    type Record = (Uuid, String, Value, Vec<u8>, Vec<u8>, bool, Value);
    let Some((id,token,summary,stamp,signature,shared,times))=sqlx::query_as::<_,Record>(
        "SELECT id,token,summary,project_stamp,fingerprint,shared,
           jsonb_build_object('imported_at',imported_at,'undone_at',undone_at)
         FROM legacy_imports WHERE project_id=$1 ORDER BY undone_at IS NULL DESC,imported_at DESC LIMIT 1 FOR UPDATE")
        .bind(pid)
        .fetch_optional(&mut **tx).await? else {return Ok(None)};
    let undone = !times["undone_at"].is_null();
    let (items, labels) = sqlx::query_as::<_, (Value, Option<i32>, Option<String>)>(
        "SELECT l.details||jsonb_build_object('id',l.id,'kind',l.kind,'source_id',l.source_id),
             n.number,CASE l.kind WHEN 'task' THEN n.checklist_title
                 WHEN 'decision' THEN CASE WHEN $3 OR d.id IS NOT NULL THEN decision_title(d.body) ELSE 'Removed in Next' END ELSE l.details->>'title' END
         FROM legacy_items l LEFT JOIN legacy_numbers n USING(import_id,kind,source_id)
         LEFT JOIN decisions d ON NOT $3 AND l.kind='decision' AND d.project_id=$2 AND d.id=l.id
         WHERE l.import_id=$1 ORDER BY l.kind COLLATE \"C\",l.source_id",
    )
    .bind(id)
    .bind(pid)
    .bind(undone)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|(item, number, title)| (item, (number, title)))
    .unzip();
    let rows = Rows {
        summary,
        items,
        ..Default::default()
    };
    // Avoid loading a growing, edited project to rediscover that its plan
    // revision or owner grant changed. The stamp alone never authorizes undo.
    let can_undo = !undone
        && !shared
        && personal(tx, pid).await?
        && target(tx, pid).await?.stamp == stamp
        && fingerprint(tx, pid, &stamp, &rows, false).await? == signature;
    Ok(Some(Receipt {
        id,
        token,
        rows,
        undone,
        can_undo,
        times,
        labels,
    }))
}

pub(super) async fn undo(tx: &mut Tx<'_>, pid: Uuid, id: Uuid) -> Api<(Value, bool)> {
    let receipt = latest(tx, pid)
        .await?
        .filter(|r| r.id == id)
        .ok_or_else(|| conflict("This import receipt is no longer current."))?;
    if receipt.undone {
        return Ok((receipt.report(), false));
    }
    if !receipt.can_undo {
        return Err(conflict(
            "This project changed after import. Undo would risk losing work or access changes.",
        ));
    }
    // Project + imported rows are still locked and the complete project
    // fingerprint matched. No project configuration is deleted or replaced.
    for t in receipt.rows.tables().into_iter().rev() {
        sqlx::query(&format!("DELETE FROM {} WHERE {}", t.name, t.scope()))
            .bind(pid)
            .execute(&mut **tx)
            .await
            .map_err(failed)?;
    }
    clean(tx, pid).await?;
    bump(tx, pid).await?;
    sqlx::query(
        "UPDATE legacy_imports SET undone_at=clock_timestamp() WHERE id=$1 AND project_id=$2",
    )
    .bind(id)
    .bind(pid)
    .execute(&mut **tx)
    .await?;
    let undone = latest(tx, pid)
        .await?
        .filter(|r| r.id == id && r.undone)
        .ok_or_else(mismatch)?;
    Ok((undone.report(), true))
}
