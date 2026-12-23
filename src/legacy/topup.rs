//! A newer export of the v1 project an import came from. New v1 records are
//! added. One that changed in v1 is updated while its Next record still reads
//! as v1 left it; otherwise the Next version stays and is listed. Nothing is
//! deleted, and a decision someone settled here is never proposed again. One
//! removed here (`clear`) comes back only when the owner asks for that, and a
//! removed flag not at all.
use super::{
    List, Rows, Tx,
    storage::{self, Receipt, failed},
};
use crate::{Api, conflict};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::types::Json;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

type Key = (String, i64);
const MAX_DOC: usize = 1024 * 1024;

fn key(item: &Value) -> Key {
    let kind = item["kind"].as_str().unwrap_or_default().to_owned();
    (kind, item["source_id"].as_i64().unwrap_or_default())
}
fn id(row: &Value) -> &str {
    row["id"].as_str().unwrap_or_default()
}
fn text<'a>(row: &'a Value, field: &str) -> &'a str {
    row[field].as_str().unwrap_or_default()
}
fn hash(value: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(value))
}
fn digest(content: &[Value]) -> String {
    hash(serde_json::to_vec(content).unwrap())
}

/// What a record says, from a file or from Next alike: its text first, then
/// its other fields, then the docs that hold its long text.
fn content(kind: &str, row: &Value, blockers: &[String], docs: &[&Value]) -> Vec<Value> {
    let fields: &[&str] = match kind {
        "stream" => &["purpose", "name"],
        "feature" => &["summary", "title", "status", "stream_id"],
        "document" => &["body", "title", "kind", "retired", "frozen", "feature_id"],
        "flag" => &["body", "title", "resolved", "priority", "feature_id"],
        "skill" => &["body", "description"],
        _ => &["body"],
    };
    let mut out: Vec<_> = fields.iter().map(|f| row[*f].clone()).collect();
    match kind {
        "feature" => out.push(json!(blockers)),
        "decision" => out.push(json!(row["status"] == "superseded")),
        _ => {}
    }
    out.extend(docs.iter().map(|d| json!([d["title"], d["body"]])));
    out
}

fn sorted(rows: &[Value]) -> HashMap<String, Vec<String>> {
    let mut all = HashMap::<String, Vec<String>>::new();
    for b in rows {
        let blocker = text(b, "blocker_id").to_owned();
        all.entry(text(b, "feature_id").to_owned())
            .or_default()
            .push(blocker);
    }
    all.values_mut().for_each(|list| list.sort());
    all
}

/// The file's side: each record's row and docs, by its Next ID.
struct Incoming<'a> {
    rows: HashMap<&'a str, &'a Value>,
    blockers: HashMap<String, Vec<String>>,
    owned: &'a HashMap<(&'static str, i64), Vec<Uuid>>,
}
impl<'a> Incoming<'a> {
    fn new(rows: &'a Rows) -> Self {
        let tables = [
            &rows.streams,
            &rows.features,
            &rows.documents,
            &rows.decisions,
            &rows.flags,
            &rows.skills,
        ];
        Self {
            rows: tables.into_iter().flatten().map(|r| (id(r), r)).collect(),
            blockers: sorted(&rows.blockers),
            owned: &rows.owned,
        }
    }
    fn doc(&self, id: &Uuid) -> &'a Value {
        self.rows[id.to_string().as_str()]
    }
    fn docs(&self, key: &Key) -> Vec<&'a Value> {
        let ids = self
            .owned
            .iter()
            .find(|(k, _)| k.0 == key.0 && k.1 == key.1);
        ids.map_or(vec![], |(_, ids)| {
            ids.iter().map(|id| self.doc(id)).collect()
        })
    }
    fn content(&self, key: &Key, id: &str) -> Vec<Value> {
        let blockers = self.blockers.get(id).map_or(&[][..], Vec::as_slice);
        content(&key.0, self.rows[id], blockers, &self.docs(key))
    }
    fn list(&self, list: &List) -> String {
        list.docs
            .iter()
            .map(|d| text(self.doc(d), "body"))
            .collect()
    }
}

/// The hashes to keep with each item, in order. A task has its own entry's
/// and its checklist's.
pub(super) fn digests(rows: &Rows) -> Vec<String> {
    let incoming = Incoming::new(rows);
    let mut tasks = HashMap::new();
    for list in &rows.lists {
        let whole = hash(incoming.list(list));
        for (task, entry) in &list.entries {
            tasks.insert(*task, hash(entry) + &whole);
        }
    }
    rows.items
        .iter()
        .map(|item| {
            let key = key(item);
            match tasks.get(&key.1).filter(|_| key.0 == "task") {
                Some(found) => found.clone(),
                None => digest(&incoming.content(&key, id(item))),
            }
        })
        .collect()
}

/// Next's side of an imported record.
struct Here<'a> {
    row: &'a Value,
    docs: Vec<&'a Value>,
    content: Vec<Value>,
}

/// Next's planning records, as far as an import could have made them.
struct Project {
    tables: HashMap<&'static str, Vec<Value>>,
    blockers: HashMap<String, Vec<String>>,
}
impl Project {
    async fn read(tx: &mut Tx<'_>, pid: Uuid, known: &[Uuid]) -> Api<Self> {
        let mut tables = HashMap::new();
        for (kind, table) in [
            ("stream", "streams"),
            ("feature", "features"),
            ("decision", "decisions"),
            ("flag", "flags"),
            ("skill", "project_skills"),
        ] {
            let sql = format!("SELECT to_jsonb(t) FROM {table} t WHERE project_id=$1");
            let rows = sqlx::query_scalar(&sql)
                .bind(pid)
                .fetch_all(&mut **tx)
                .await?;
            tables.insert(kind, rows);
        }
        let docs = sqlx::query_scalar(
            "SELECT to_jsonb(d) FROM documents d WHERE project_id=$1
             AND (id=ANY($2) OR title LIKE 'V1 %' OR title LIKE '%(part % of %)') ORDER BY length(title),title",
        )
        .bind(pid)
        .bind(known)
        .fetch_all(&mut **tx)
        .await?;
        tables.insert("document", docs);
        let blockers: Vec<Value> = sqlx::query_scalar(
            "SELECT to_jsonb(b) FROM feature_blockers b JOIN features f ON f.id=b.feature_id WHERE f.project_id=$1",
        )
        .bind(pid)
        .fetch_all(&mut **tx)
        .await?;
        Ok(Self {
            tables,
            blockers: sorted(&blockers),
        })
    }
    fn rows(&self) -> HashMap<&str, &Value> {
        self.tables.values().flatten().map(|r| (id(r), r)).collect()
    }
}

/// The docs an import added for a record's long text, by the titles
/// `format.rs` gives them.
fn long_text<'a>(
    key: &Key,
    row: &Value,
    docs: &'a [Value],
    imported: &HashSet<&str>,
) -> Vec<&'a Value> {
    let name = format!("V1 {} #{}", key.0, key.1);
    let part = text(row, "title").rsplit_once(" (part 1 of ");
    docs.iter()
        .filter(|d| !imported.contains(id(d)))
        .filter(|d| {
            let title = text(d, "title");
            if key.0 == "document" {
                return part.is_some_and(|(base, end)| {
                    d["feature_id"] == row["feature_id"]
                        && title
                            .strip_prefix(base)
                            .is_some_and(|rest| rest.starts_with(" (part ") && rest.ends_with(end))
                });
            }
            title
                .strip_prefix(&name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ']))
        })
        .collect()
}

/// Whether v1's own facts about a record moved since the ledger was written.
/// Only for an import from before digests.
fn facts_changed(old: &Value, new: &Value) -> bool {
    let decision = old["kind"] == "decision";
    (old["status"] == "superseded") != (new["status"] == "superseded")
        || old.as_object().unwrap().iter().any(|(field, value)| {
            !matches!(field.as_str(), "id" | "changes" | "outcome")
                && !(decision && field == "status")
                && new[field] != *value
        })
}

/// A checklist entry's text after its bullet and box: ticking it here is not
/// a change in v1.
fn holds(list: &str, entry: &str) -> bool {
    let line = entry.trim_start_matches('\n').trim_start_matches("- ");
    let line = line
        .strip_prefix("[x] ")
        .or(line.strip_prefix("[ ] "))
        .unwrap_or(line)
        .trim_end();
    list.match_indices(line).any(|(at, _)| {
        let rest = &list[at + line.len()..];
        let next = rest.trim_start();
        rest.is_empty()
            || rest.starts_with('\n') && (next.is_empty() || next.starts_with(['-', '…']))
    })
}

/// What a newer export would do here. `rows` keeps only what is written.
pub(super) struct Plan {
    items: Vec<Value>,
    digests: Vec<String>,
    fresh: Rows,
    changed: HashMap<&'static str, Vec<Value>>,
    pub summary: Value,
}

/// `again` proposes the decisions removed here once more.
pub(super) async fn plan(
    tx: &mut Tx<'_>,
    pid: Uuid,
    saved: &Receipt,
    rows: Rows,
    again: bool,
) -> Api<Plan> {
    let digests = digests(&rows);
    let bases: HashMap<Key, String> = sqlx::query_as::<_, (String, i64, String)>(
        "SELECT kind,source_id,digest FROM legacy_items WHERE import_id=$1 AND digest IS NOT NULL",
    )
    .bind(saved.id)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|(kind, source, digest)| ((kind, source), digest))
    .collect();
    let old: HashMap<Key, &Value> = saved.rows.items.iter().map(|i| (key(i), i)).collect();
    let known: Vec<Uuid> = old.values().filter_map(|i| id(i).parse().ok()).collect();
    let project = Project::read(tx, pid, &known).await?;
    let current = project.rows();
    let imported: HashSet<&str> = old.values().map(|i| id(i)).collect();
    let incoming = Incoming::new(&rows);
    let here = |key: &Key| {
        let row = *current.get(id(old[key]))?;
        let docs = long_text(key, row, &project.tables["document"], &imported);
        let blockers = project.blockers.get(id(row)).map_or(&[][..], Vec::as_slice);
        let content = content(&key.0, row, blockers, &docs);
        Some(Here { row, docs, content })
    };
    let removed = |key: &Key| {
        let before = old
            .get(key)
            .filter(|_| matches!(key.0.as_str(), "decision" | "flag"));
        before.is_some_and(|i| !current.contains_key(id(i)))
    };

    // The same v1 project numbers its records the same way for good. Another
    // project's records only share the numbers.
    let (mut both, mut agree) = (0, 0);
    for item in &rows.items {
        let key = key(item);
        let Some(before) = old.get(&key) else {
            continue;
        };
        both += 1;
        let same = match key.0.as_str() {
            // Its text is gone here. The hash still tells, or v1's date.
            "decision" if removed(&key) => match bases.get(&key) {
                Some(base) => *base == digest(&incoming.content(&key, id(item))),
                None => before["decision_date"] == item["decision_date"],
            },
            "decision" => {
                here(&key).is_some_and(|h| h.row["body"] == incoming.rows[id(item)]["body"])
            }
            "flag" => {
                before["title"] == item["title"] && before["created_date"] == item["created_date"]
            }
            _ => before["title"] == item["title"],
        };
        agree += usize::from(same);
    }
    if agree * 2 <= both {
        return Err(conflict(
            "This export is from another v1 project. Choose one from the project this import came from.",
        ));
    }

    let mut items = rows.items.clone();
    let mut new = HashSet::<String>::new();
    let mut changed = HashMap::<&'static str, Vec<Value>>::new();
    for item in items.iter_mut().filter(|i| i["kind"] != "task") {
        let key = key(item);
        let docs = incoming.docs(&key);
        let back = again && key.0 == "decision" && removed(&key);
        let Some(before) = old.get(&key).filter(|_| !back) else {
            item["outcome"] = json!("new");
            new.insert(id(item).to_owned());
            // The docs with its long text stayed when it was removed.
            let there = match back {
                true => long_text(&key, &Value::Null, &project.tables["document"], &imported),
                false => vec![],
            };
            let same = |a: &Value, b: &Value| a["title"] == b["title"] && a["body"] == b["body"];
            if !docs.iter().all(|d| there.iter().any(|t| same(d, t))) {
                new.extend(docs.iter().map(|d| id(d).to_owned()));
            }
            continue;
        };
        let row = incoming.rows[id(item)];
        let next = incoming.content(&key, id(item));
        let base = bases.get(&key);
        if key.0 == "decision" && item["status"] != "superseded" {
            item["status"] = before["status"].clone();
        }
        let Some(here) = here(&key) else {
            if !removed(&key) && base.is_some_and(|b| *b != digest(&next)) {
                item["outcome"] = json!("kept");
            }
            continue;
        };
        let fields = next.len() - docs.len();
        let moved = match base {
            Some(base) => *base != digest(&next),
            None => {
                facts_changed(before, item)
                    || here.content[0] != next[0]
                    || here.content[fields..] != next[fields..]
            }
        };
        if here.content == next || !moved {
            continue;
        }
        let edited = match base {
            Some(base) => *base != digest(&here.content),
            None => {
                let touched = |r: &Value| r["revision"].as_i64().is_some_and(|n| n > 1);
                touched(here.row)
                    || here.docs.iter().any(|d| touched(d))
                    || here.docs.len() < docs.len() && here.content[..fields] == next[..fields]
                    || key.0 == "document" && here.row["frozen"] != before["frozen"]
            }
        };
        let settled = match key.0.as_str() {
            "decision" => {
                here.row["status"] != "proposed"
                    && !(here.row["status"] == "superseded" && row["status"] == "superseded")
            }
            "skill" => here.row["enabled"] == true,
            _ => false,
        };
        if edited || settled {
            item["outcome"] = json!("kept");
            continue;
        }
        item["outcome"] = json!("updated");
        let (table, _) = TABLES.iter().find(|(_, k)| *k == key.0).unwrap();
        changed.entry(table).or_default().push(row.clone());
        for (n, doc) in docs.iter().enumerate() {
            if let Some(there) = here.docs.get(n) {
                if there["title"] != doc["title"] || there["body"] != doc["body"] {
                    let mut doc = (*doc).clone();
                    doc["id"] = there["id"].clone();
                    changed.entry("documents").or_default().push(doc);
                }
            } else {
                new.insert(id(doc).to_owned());
            }
        }
    }

    // Tasks live in one checklist per v1 document.
    let mut added = Vec::new();
    let mut tasks = HashMap::<i64, (Option<&str>, String)>::new();
    let mut before = HashMap::<i64, Vec<&Value>>::new();
    for item in old.values().filter(|i| i["kind"] == "task") {
        let document = item["document_id"].as_i64().unwrap_or_default();
        before.entry(document).or_default().push(item);
    }
    let facts: HashMap<Key, &Value> = rows.items.iter().map(|i| (key(i), i)).collect();
    for list in &rows.lists {
        let first = incoming.doc(&list.docs[0]);
        let Some(before) = before.get(&list.document) else {
            new.extend(list.docs.iter().map(Uuid::to_string));
            tasks.extend(
                list.entries
                    .iter()
                    .map(|(t, _)| (*t, (Some("new"), String::new()))),
            );
            continue;
        };
        let mut ids: Vec<&str> = before.iter().map(|i| id(i)).collect();
        ids.sort_unstable();
        ids.dedup();
        let there: Vec<&Value> = ids.iter().filter_map(|i| current.get(i).copied()).collect();
        let whole = there
            .iter()
            .map(|d| text(d, "body"))
            .collect::<Vec<_>>()
            .join("\n");
        let listed: HashSet<i64> = list.entries.iter().map(|(t, _)| *t).collect();
        let base = before.iter().find_map(|i| bases.get(&key(i))?.get(64..));
        let untouched = ids.len() == 1
            && there.len() == 1
            && list.docs.len() == 1
            && before.iter().all(|i| listed.contains(&key(i).1))
            && match base {
                Some(base) => base == hash(&whole),
                None => there[0]["revision"] == 1,
            };
        let mut extra = String::new();
        for (task, entry) in &list.entries {
            let task_key = ("task".to_owned(), *task);
            let outcome = match old.get(&task_key) {
                None => {
                    extra.push_str(entry);
                    Some("new")
                }
                Some(_) if holds(&whole, entry) => None,
                Some(_) => {
                    // Without a hash, an edit here reads like a change in v1.
                    let base = bases.get(&task_key);
                    let moved = base.is_none_or(|b| !b.starts_with(&hash(entry)));
                    moved.then_some(if untouched { "updated" } else { "kept" })
                }
            };
            let at = match outcome {
                Some("new") => there.last().map_or("", |d| id(d)).to_owned(),
                _ => old.get(&task_key).map_or("", |i| id(i)).to_owned(),
            };
            tasks.insert(*task, (outcome, at));
        }
        let mut doc = first.clone();
        if untouched {
            if whole != text(first, "body") {
                doc["id"] = there[0]["id"].clone();
                changed.entry("documents").or_default().push(doc);
            }
        } else if !extra.is_empty() {
            // An edited checklist keeps its edits. Its new tasks go at the end.
            match there.last() {
                Some(last)
                    if last["frozen"] != true
                        && text(last, "body").len() + extra.len() < MAX_DOC =>
                {
                    let mut last = (*last).clone();
                    last["body"] = json!(format!("{}\n{extra}", text(&last, "body").trim_end()));
                    changed.entry("documents").or_default().push(last);
                }
                _ => {
                    doc["body"] = json!(format!("# {}\n{extra}", text(first, "title")));
                    for (task, _) in &list.entries {
                        if let Some((Some("new"), at)) = tasks.get_mut(task) {
                            *at = id(first).to_owned();
                        }
                    }
                    added.push(doc);
                }
            }
        }
    }
    for item in items.iter_mut().filter(|i| i["kind"] == "task") {
        let (outcome, at) = &tasks[&key(item).1];
        if !at.is_empty() {
            item["id"] = json!(at);
        }
        if let Some(outcome) = outcome {
            item["outcome"] = json!(outcome);
        }
    }

    // A new v1 ruling that replaces one in force here is proposed as its
    // replacement, unless several would replace the same one.
    let mut replaces = HashMap::<&str, Vec<&str>>::new();
    for item in items.iter().filter(|i| i["kind"] == "decision") {
        if item["outcome"] != "new" || item["status"] == "superseded" {
            continue;
        }
        let mut parent = item["supersedes"].as_i64();
        while let Some(source) = parent {
            let key = ("decision".to_owned(), source);
            if let Some(before) = old.get(&key) {
                if current
                    .get(id(before))
                    .is_some_and(|d| d["status"] == "active")
                {
                    replaces.entry(id(before)).or_default().push(id(item));
                }
                break;
            }
            parent = facts.get(&key).and_then(|i| i["supersedes"].as_i64());
        }
    }
    let replaces: HashMap<String, String> = replaces
        .into_iter()
        .filter(|(_, by)| by.len() == 1)
        .map(|(old, by)| (by[0].to_owned(), old.to_owned()))
        .collect();

    let count = |name: &str| items.iter().filter(|i| i["outcome"] == name).count();
    let (adding, updating, keeping) = (count("new"), count("updated"), count("kept"));
    let now: HashSet<Key> = items.iter().map(key).collect();
    let skipped = rows.summary["flagged_skills"].as_array().map_or(0, |list| {
        let was = |s: &&Value| {
            old.contains_key(&("skill".into(), s["source_id"].as_i64().unwrap_or_default()))
        };
        list.iter().filter(was).count()
    });
    let mut summary = rows.summary.clone();
    summary["topup"] = json!({"new":adding,"updated":updating,"kept":keeping,
        "undo":saved.can_undo,
        "missing":old.keys().filter(|k| !now.contains(*k)).count() - skipped});
    let gone = |kind| now.iter().filter(|k| k.0 == kind && removed(k)).count();
    let decisions = if again { 0 } else { gone("decision") };
    let flags = gone("flag");
    for (name, gone) in [("removed", decisions), ("removed_flags", flags)] {
        if gone > 0 {
            summary["topup"][name] = json!(gone);
        }
    }
    summary["topup"]["unchanged"] =
        json!(items.len() - adding - updating - keeping - decisions - flags);

    let only = |list: &[Value], field: &str| -> Vec<Value> {
        list.iter()
            .filter(|r| new.contains(text(r, field)))
            .cloned()
            .collect()
    };
    let mut fresh = Rows {
        streams: only(&rows.streams, "id"),
        features: only(&rows.features, "id"),
        decisions: only(&rows.decisions, "id"),
        documents: only(&rows.documents, "id"),
        flags: only(&rows.flags, "id"),
        skills: only(&rows.skills, "id"),
        blockers: only(&rows.blockers, "feature_id"),
        ..Default::default()
    };
    fresh.documents.extend(added);
    for row in &mut fresh.decisions {
        if let Some(old) = replaces.get(id(row)) {
            row["supersedes"] = json!(old);
        }
    }
    // A name this project took meanwhile stays its own.
    let sources: HashMap<&str, i64> = items.iter().map(|i| (id(i), key(i).1)).collect();
    for (kind, table) in [("stream", "streams"), ("skill", "project_skills")] {
        let incoming = if kind == "stream" {
            &mut fresh.streams
        } else {
            &mut fresh.skills
        };
        let rows = incoming
            .iter_mut()
            .chain(changed.get_mut(table).into_iter().flatten());
        for row in rows {
            let taken = project.tables[kind].iter().any(|other| {
                other["id"] != row["id"]
                    && text(other, "name").to_lowercase() == text(row, "name").to_lowercase()
            });
            if taken {
                let suffix = match kind {
                    "stream" => format!(" (v1 #{})", sources[id(row)]),
                    _ => format!("-v1-{}", sources[id(row)]),
                };
                let name = text(row, "name");
                let room = if kind == "stream" { 240 } else { 63 } - suffix.len();
                row["name"] = json!(format!(
                    "{}{suffix}",
                    &name[..name.floor_char_boundary(room)]
                ));
            }
        }
    }
    let blockers = changed.get("features").into_iter().flatten().flat_map(|f| {
        let list = incoming.blockers.get(id(f)).map_or(&[][..], Vec::as_slice);
        list.iter()
            .map(|b| json!({"feature_id":f["id"],"blocker_id":b}))
    });
    let blockers: Vec<_> = blockers.collect();
    changed.insert("feature_blockers", blockers);
    Ok(Plan {
        items,
        digests,
        fresh,
        changed,
        summary,
    })
}

const TABLES: [(&str, &str); 6] = [
    ("streams", "stream"),
    ("features", "feature"),
    ("documents", "document"),
    ("decisions", "decision"),
    ("flags", "flag"),
    ("project_skills", "skill"),
];

impl Plan {
    /// The preview's list: what would be added, updated or kept.
    pub fn listed(self) -> (Value, Vec<Value>) {
        let listed = self.items.into_iter().filter(|i| i["outcome"].is_string());
        (self.summary, listed.collect())
    }

    pub async fn save(
        self,
        tx: &mut Tx<'_>,
        pid: Uuid,
        saved: &Receipt,
        token: &str,
    ) -> Api<Value> {
        storage::insert(tx, pid, &self.fresh).await?;
        let none = Vec::new();
        let rows = |table: &str| Json(self.changed.get(table).unwrap_or(&none));
        // Accepting it carries the replaced ruling's links, and this one.
        sqlx::query(
            "INSERT INTO decision_links(decision_id,feature_id)
             SELECT (d->>'id')::uuid,m.id FROM jsonb_array_elements($1) d
             JOIN jsonb_array_elements($2) i ON i->>'kind'='decision' AND i->>'id'=d->>'id'
             JOIN LATERAL (SELECT (f->>'id')::uuid AS id FROM jsonb_array_elements($2) f
                 WHERE f->>'kind'='feature' AND f->'source_id'=i->'linked_feature_id') m ON true
             WHERE d->>'supersedes' IS NOT NULL",
        )
        .bind(Json(&self.fresh.decisions))
        .bind(Json(&self.items))
        .execute(&mut **tx)
        .await
        .map_err(failed)?;
        for (table, sql) in [
            ("streams", "UPDATE streams t SET name=r.name,purpose=r.purpose
                FROM jsonb_populate_recordset(NULL::streams,$2) r WHERE t.project_id=$1 AND t.id=r.id"),
            ("features", "UPDATE features t SET stream_id=r.stream_id,title=r.title,summary=r.summary,status=r.status,
                    revision=t.revision+1,updated_at=now()
                FROM jsonb_populate_recordset(NULL::features,$2) r WHERE t.project_id=$1 AND t.id=r.id"),
            ("features", "DELETE FROM feature_blockers b USING jsonb_populate_recordset(NULL::features,$2) r
                WHERE b.feature_id=r.id AND EXISTS(SELECT FROM features f WHERE f.id=r.id AND f.project_id=$1)"),
            // The version it replaces stays in the document's history.
            ("documents", "INSERT INTO document_revisions(document_id,revision,updated_at,title,body,kind,feature_id,retired,feature_ref,changed_by,changed_via)
                SELECT d.id,d.revision,d.updated_at,d.title,d.body,d.kind,d.feature_id,d.retired,n.revision_feature,n.changed_by,n.changed_via
                FROM documents d JOIN document_numbers n ON n.document_id=d.id
                JOIN jsonb_populate_recordset(NULL::documents,$2) r ON r.id=d.id WHERE d.project_id=$1"),
            ("documents", "UPDATE documents t SET feature_id=r.feature_id,title=r.title,body=r.body,kind=r.kind,
                    retired=r.retired,frozen=r.frozen,revision=t.revision+1,updated_at=clock_timestamp()
                FROM jsonb_populate_recordset(NULL::documents,$2) r WHERE t.project_id=$1 AND t.id=r.id"),
            ("documents", "UPDATE document_numbers n SET revision_feature=feature_reference($1,r.feature_id)
                FROM jsonb_populate_recordset(NULL::documents,$2) r WHERE n.project_id=$1 AND n.document_id=r.id"),
            ("decisions", "UPDATE decisions t SET body=r.body,status=r.status
                FROM jsonb_populate_recordset(NULL::decisions,$2) r WHERE t.project_id=$1 AND t.id=r.id"),
            ("flags", "UPDATE flags t SET feature_id=r.feature_id,title=r.title,body=r.body,resolved=r.resolved,
                    priority=r.priority,revision=t.revision+1,updated_at=now()
                FROM jsonb_populate_recordset(NULL::flags,$2) r WHERE t.project_id=$1 AND t.id=r.id"),
            ("project_skills", "UPDATE project_skills t SET description=r.description,body=r.body,revision=t.revision+1
                FROM jsonb_populate_recordset(NULL::project_skills,$2) r WHERE t.project_id=$1 AND t.id=r.id"),
        ] {
            if self.changed.get(table).is_some_and(|rows| !rows.is_empty()) {
                sqlx::query(sql)
                    .bind(pid)
                    .bind(rows(table))
                    .execute(&mut **tx)
                    .await
                    .map_err(failed)?;
            }
        }
        // A blocker someone linked here could close a circle. That link wins.
        for link in &rows("feature_blockers").0[..] {
            sqlx::query(
                "WITH RECURSIVE deps(id) AS (SELECT $2::uuid
                    UNION SELECT b.blocker_id FROM feature_blockers b JOIN deps d ON d.id=b.feature_id)
                 INSERT INTO feature_blockers SELECT $1,$2 WHERE NOT EXISTS(SELECT FROM deps WHERE id=$1)
                 ON CONFLICT DO NOTHING",
            )
            .bind(id_of(link, "feature_id"))
            .bind(id_of(link, "blocker_id"))
            .execute(&mut **tx)
            .await
            .map_err(failed)?;
        }
        storage::record(tx, saved.id, &self.items, &self.digests).await?;
        storage::renew(tx, pid, saved, self.summary, token).await
    }
}

fn id_of(row: &Value, field: &str) -> Option<Uuid> {
    text(row, field).parse().ok()
}
