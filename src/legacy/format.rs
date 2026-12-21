//! Closed, versioned schema. Reject malformed or extra data even if the
//! producer is a hand-edited copy, including missing nullable fields.
use super::Rows;
use crate::{Api, bad};
use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::{self, Write};
use std::marker::PhantomData;
use uuid::Uuid;

const MAX_ID: i64 = (1 << 53) - 1;
const MAX_DOC: usize = 1024 * 1024;
const MAX_NOTE: usize = 16 * 1024;

// serde's normal struct decoder also accepts positional arrays. Require
// named keys, and bound each collection *during* decoding.
struct Object<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
    type Value = T;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a knowledge record")
    }
    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::deserialize(de::value::MapAccessDeserializer::new(map))
    }
}
impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for Object<T> {
    type Value = T;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<T, D::Error> {
        d.deserialize_map(self)
    }
}
fn object<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<T, D::Error> {
    Object(PhantomData).deserialize(d)
}
fn list<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    struct List<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for List<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a list of knowledge records")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut rows = Vec::new();
            while let Some(row) = seq.next_element_seed(Object(PhantomData))? {
                if rows.len() == 10_000 {
                    return Err(de::Error::custom("Too many records"));
                }
                rows.push(row);
            }
            Ok(rows)
        }
    }
    d.deserialize_seq(List(PhantomData))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    format: String,
    version: u8,
    #[serde(deserialize_with = "object")]
    source: Source,
    #[serde(deserialize_with = "object")]
    skipped: Skipped,
    #[serde(deserialize_with = "list")]
    streams: Vec<Stream>,
    #[serde(deserialize_with = "list")]
    features: Vec<Feature>,
    #[serde(deserialize_with = "list")]
    blockers: Vec<Blocker>,
    #[serde(deserialize_with = "list")]
    documents: Vec<Document>,
    #[serde(deserialize_with = "list")]
    decisions: Vec<Decision>,
    #[serde(deserialize_with = "list")]
    flags: Vec<Flag>,
    #[serde(deserialize_with = "list")]
    tasks: Vec<Task>,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Source {
    name: String,
    sha256: String,
}
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Skipped {
    deleted_streams: i64,
    deleted_decisions: i64,
    deleted_flags: i64,
    system_flags: i64,
    skills: i64,
    links_to_deleted_streams: i64,
    links_to_deleted_decisions: i64,
    links_to_excluded_flags: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stream {
    id: i64,
    name: String,
    purpose: String,
    standing: String,
    status: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Feature {
    id: i64,
    #[serde(deserialize_with = "Option::deserialize")]
    stream_id: Option<i64>,
    title: String,
    summary: String,
    status: String,
    sort_order: i32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Blocker {
    feature_id: i64,
    blocker_id: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    id: i64,
    #[serde(deserialize_with = "Option::deserialize")]
    feature_id: Option<i64>,
    kind: String,
    seq: i64,
    title: String,
    body: String,
    frozen: bool,
    #[serde(deserialize_with = "Option::deserialize")]
    frozen_date: Option<String>,
    retired: bool,
    #[serde(deserialize_with = "Option::deserialize")]
    retired_date: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    superseded_by: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    id: i64,
    #[serde(deserialize_with = "Option::deserialize")]
    feature_id: Option<i64>,
    #[serde(deserialize_with = "Option::deserialize")]
    document_id: Option<i64>,
    decision: String,
    rationale: String,
    priority: String,
    decision_date: String,
    #[serde(deserialize_with = "Option::deserialize")]
    supersedes: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Flag {
    id: i64,
    #[serde(deserialize_with = "Option::deserialize")]
    feature_id: Option<i64>,
    title: String,
    body: String,
    priority: String,
    resolved: bool,
    created_date: String,
    #[serde(deserialize_with = "Option::deserialize")]
    resolved_date: Option<String>,
    resolution_notes: String,
    #[serde(deserialize_with = "Option::deserialize")]
    parent_id: Option<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Task {
    id: i64,
    feature_id: i64,
    document_id: i64,
    seq: i64,
    title: String,
    description: String,
    status: String,
    #[serde(deserialize_with = "Option::deserialize")]
    completed_date: Option<String>,
    resolution_notes: String,
}

struct Ids(HashMap<i64, Uuid>);
impl Ids {
    fn new(ids: impl Iterator<Item = i64>, kind: &str) -> Api<Self> {
        let mut map = HashMap::new();
        for id in ids {
            if !(1..=MAX_ID).contains(&id) || map.insert(id, Uuid::new_v4()).is_some() {
                return Err(bad(&format!("Invalid or duplicate v1 {kind} ID.")));
            }
        }
        Ok(Self(map))
    }
    fn get(&self, id: i64) -> Api<Uuid> {
        self.0.get(&id).copied().ok_or_else(|| {
            bad(&format!(
                "Unknown v1 reference #{id}. Check all links in the file."
            ))
        })
    }
    fn link(&self, id: Option<i64>) -> Api<Option<Uuid>> {
        id.map(|id| self.get(id)).transpose()
    }
    // Topological sort without recursion, including long edited chains.
    fn dag(&self, edges: impl Iterator<Item = (i64, i64)>, kind: &str) -> Api<()> {
        let mut remaining = HashMap::<_, usize>::new();
        let mut next = HashMap::<_, Vec<_>>::new();
        let mut unique = HashSet::new();
        for (a, b) in edges {
            if !self.0.contains_key(&a) || !self.0.contains_key(&b) || !unique.insert((a, b)) {
                return Err(bad(&format!(
                    "Missing or duplicate {kind} link from #{a} to #{b}."
                )));
            }
            *remaining.entry(b).or_default() += 1;
            next.entry(a).or_default().push(b);
        }
        let mut roots: Vec<_> = self
            .0
            .keys()
            .copied()
            .filter(|id| !remaining.contains_key(id))
            .collect();
        while let Some(id) = roots.pop() {
            for target in next.remove(&id).unwrap_or_default() {
                let degree = remaining.get_mut(&target).unwrap();
                *degree -= 1;
                if *degree == 0 {
                    roots.push(target);
                }
            }
        }
        if !next.is_empty() {
            return Err(bad(&format!("Cycle in v1 {kind} links.")));
        }
        Ok(())
    }
}
fn bounded(value: &str, max: usize) -> bool {
    value.len() <= max && !value.contains('\0')
}
fn title(value: &str) -> bool {
    bounded(value, 240) && !value.trim().is_empty()
}
fn date(value: &Option<String>) -> bool {
    value.as_ref().is_none_or(|v| bounded(v, 128))
}
// Title within Next's 240-byte limit and Markdown body for a long flag.
fn flag_text(id: i64, title: &str, text: &str) -> Api<(String, String)> {
    let mut name = format!("V1 flag #{id} · {title}");
    if name.len() > 240 {
        name.truncate(name.floor_char_boundary(237));
        name.push('…');
    }
    let body = format!("# {name}\n\n{text}\n");
    if body.len() > MAX_DOC {
        return Err(bad(&format!("Flag #{id} exceeds the 1 MiB text limit.")));
    }
    Ok((body, name))
}

pub(super) fn decode(bytes: &[u8], activate: bool, preview: bool) -> Api<Rows> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let parsed = object::<File, _>(&mut de).and_then(|input| de.end().map(|_| input));
    // Never reflect the offending text or field names back to logs or UI.
    let input = parsed.map_err(|e| bad(&format!(
        "Invalid v1 knowledge file at line {}, column {}. Check the export format, required fields and 10,000 row limit per list.",
        e.line(), e.column()
    )))?;
    input.prepare(activate, preview)
}

impl File {
    fn prepare(mut self, activate: bool, preview: bool) -> Api<Rows> {
        if self.format != "subfloor-v1-knowledge" || self.version != 1 {
            return Err(bad(
                "Unsupported knowledge format. Use subfloor-v1-export version 1.",
            ));
        }
        if !title(&self.source.name)
            || self.source.name.contains(['/', '\\'])
            || self.source.sha256.len() != 64
            || !self
                .source
                .sha256
                .bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
        {
            return Err(bad("Check the source name and backup SHA-256."));
        }
        let skipped = json!(self.skipped);
        if skipped
            .as_object()
            .unwrap()
            .values()
            .any(|count| !(0..=MAX_ID).contains(&count.as_i64().unwrap()))
        {
            return Err(bad("Invalid skipped counts."));
        }
        let streams = Ids::new(self.streams.iter().map(|s| s.id), "stream")?;
        let features = Ids::new(self.features.iter().map(|s| s.id), "feature")?;
        let documents = Ids::new(self.documents.iter().map(|s| s.id), "document")?;
        let decisions = Ids::new(self.decisions.iter().map(|s| s.id), "decision")?;
        let flags = Ids::new(self.flags.iter().map(|s| s.id), "flag")?;
        Ids::new(self.tasks.iter().map(|s| s.id), "task")?;
        features.dag(
            self.blockers.iter().map(|b| (b.feature_id, b.blocker_id)),
            "blocker",
        )?;
        documents.dag(
            self.documents
                .iter()
                .filter_map(|d| Some((d.id, d.superseded_by?))),
            "document replacement",
        )?;
        decisions.dag(
            self.decisions
                .iter()
                .filter_map(|d| Some((d.id, d.supersedes?))),
            "decision replacement",
        )?;
        flags.dag(
            self.flags.iter().filter_map(|f| Some((f.id, f.parent_id?))),
            "flag parent",
        )?;

        let superseded: HashSet<_> = self.decisions.iter().filter_map(|d| d.supersedes).collect();
        if self.decisions.len() - superseded.len() > 500 {
            return Err(bad(
                "Next can display up to 500 current decisions. Review the decision list before importing.",
            ));
        }
        let mut rows = Rows::default();
        let mut names = HashSet::new();
        for s in &self.streams {
            if !title(&s.name)
                || !names.insert(s.name.trim().to_lowercase())
                || !bounded(&s.purpose, MAX_NOTE)
                || !bounded(&s.standing, MAX_NOTE)
                || !matches!(s.status.as_str(), "active" | "inactive" | "paused")
            {
                return Err(bad(&format!("Invalid stream #{} or duplicate name.", s.id)));
            }
            let mut purpose = s.purpose.clone();
            if s.status != "active" {
                write!(purpose, "\n\nV1 status: {}", s.status).unwrap();
            }
            if !s.standing.is_empty() {
                write!(purpose, "\n\nV1 standing (reference):\n{}", s.standing).unwrap();
            }
            let id = streams.get(s.id)?;
            rows.streams
                .push(json!({"id":id,"name":s.name,"purpose":purpose,"parent_id":null}));
            rows.items.push(
                json!({"id":id,"kind":"stream","source_id":s.id,"title":s.name,"status":s.status}),
            );
        }
        let mut blockers = HashMap::<_, Vec<_>>::new();
        for b in &self.blockers {
            blockers.entry(b.feature_id).or_default().push(b.blocker_id);
            rows.blockers.push(json!({"feature_id":features.get(b.feature_id)?,"blocker_id":features.get(b.blocker_id)?}));
        }
        for f in &self.features {
            if !title(&f.title)
                || !bounded(&f.summary, MAX_NOTE)
                || !matches!(
                    f.status.as_str(),
                    "brainstorm"
                        | "in_progress"
                        | "next"
                        | "near_term"
                        | "long_term"
                        | "shipped"
                        | "retired"
                )
            {
                return Err(bad(&format!("Invalid feature #{}.", f.id)));
            }
            let id = features.get(f.id)?;
            rows.features.push(
                json!({"id":id,"stream_id":streams.link(f.stream_id)?,"title":f.title,
                "summary":f.summary,"criteria":"","status":f.status,"revision":1}),
            );
            rows.items.push(json!({"id":id,"kind":"feature","source_id":f.id,"title":f.title,"status":f.status,
                "stream_id":f.stream_id,"sort_order":f.sort_order,"blockers":blockers.remove(&f.id).unwrap_or_default()}));
        }
        let mut doc_features = HashMap::new();
        let mut lineages = HashSet::new();
        for d in &self.documents {
            if !title(&d.title)
                || !bounded(&d.body, MAX_DOC)
                || !matches!(d.kind.as_str(), "spec" | "doc")
                || !(1..=MAX_ID).contains(&d.seq)
                || (d.feature_id.is_some() && !lineages.insert((d.feature_id, &d.kind, d.seq)))
                || !date(&d.frozen_date)
                || !date(&d.retired_date)
                || (d.superseded_by.is_some() && !d.retired)
            {
                return Err(bad(&format!(
                    "Invalid v1 document #{}. Check the status, version, title and 1 MiB Markdown limit.",
                    d.id
                )));
            }
            let id = documents.get(d.id)?;
            doc_features.insert(d.id, d.feature_id);
            rows.documents.push(json!({"id":id,"feature_id":features.link(d.feature_id)?,"title":d.title,"kind":d.kind,
                "revision":1,"body":d.body,"retired":d.retired,"frozen":d.frozen}));
            let status = if d.retired {
                "retired"
            } else if d.frozen {
                "frozen"
            } else {
                "draft"
            };
            rows.items.push(json!({"id":id,"kind":"document","source_id":d.id,"title":d.title,"status":status,
                "feature_id":d.feature_id,"seq":d.seq,"doc_kind":d.kind,"frozen":d.frozen,"frozen_date":d.frozen_date,
                "retired":d.retired,"retired_date":d.retired_date,"superseded_by":d.superseded_by}));
        }
        // A run takes at most 20 linked active decisions within 16 KiB.
        let mut context = HashMap::<i64, (usize, usize)>::new();
        for d in &self.decisions {
            if d.decision.trim().is_empty()
                || !bounded(&d.decision, MAX_NOTE)
                || !bounded(&d.rationale, MAX_NOTE)
                || !matches!(d.priority.as_str(), "M" | "m")
                || !bounded(&d.decision_date, 128)
            {
                return Err(bad(&format!("Invalid decision #{}.", d.id)));
            }
            documents.link(d.document_id)?;
            let doc_feature = d.document_id.and_then(|id| doc_features[&id]);
            if d.feature_id.is_some() && doc_feature.is_some() && doc_feature != d.feature_id {
                return Err(bad(&format!(
                    "Decision #{} and its document refer to different features.",
                    d.id
                )));
            }
            // A document-only decision inherits its document's feature.
            // Retain both the original and the effective link in the map.
            let linked_feature = d.feature_id.or(doc_feature);
            let feature = features.link(linked_feature)?;
            let id = decisions.get(d.id)?;
            let status = if superseded.contains(&d.id) {
                "superseded"
            } else if activate {
                "active"
            } else {
                "proposed"
            };
            let mut body = d.decision.clone();
            if !d.rationale.is_empty() {
                write!(body, "\n\nRationale: {}", d.rationale).unwrap();
            }
            if let Some(fid) = linked_feature
                && !superseded.contains(&d.id)
            {
                let (count, bytes) = context.entry(fid).or_default();
                *count += 1;
                *bytes += body.len();
            }
            if status == "active"
                && let Some(fid) = feature
            {
                rows.links.push(json!({"feature_id":fid,"decision_id":id}));
            }
            // v1 allows branching history. The receipt carries all its edges.
            // Next proposals are new roots so accepting one cannot retire a sibling.
            rows.decisions.push(
                json!({"id":id,"author":"local","accepted_by":(status=="active").then_some("local"),
                "body":body,"status":status,"supersedes":null}),
            );
            let mut item = json!({"id":id,"kind":"decision","source_id":d.id,"title":format!("Decision #{}",d.id),
                "status":status,"feature_id":d.feature_id,"linked_feature_id":linked_feature,
                "document_id":d.document_id,"supersedes":d.supersedes,
                "priority":d.priority,"decision_date":d.decision_date});
            if preview {
                item["text"] = json!(body);
            }
            rows.items.push(item);
        }
        let mut overflow = 0;
        for f in &self.flags {
            if !title(&f.title)
                || !bounded(&f.body, MAX_DOC)
                || !bounded(&f.resolution_notes, MAX_DOC)
                || !matches!(f.priority.as_str(), "High" | "Medium" | "Low")
                || !bounded(&f.created_date, 128)
                || !date(&f.resolved_date)
            {
                return Err(bad(&format!("Invalid flag #{}.", f.id)));
            }
            let id = flags.get(f.id)?;
            let feature = features.link(f.feature_id)?;
            let mut body = f.body.clone();
            if !f.resolution_notes.is_empty() {
                write!(body, "\n\nResolution: {}", f.resolution_notes).unwrap();
            }
            if body.len() > MAX_NOTE {
                // v1 flags can hold pasted logs. Next edits a flag within
                // 16 KiB, so the complete text moves to a linked document.
                let (doc, name) = flag_text(f.id, &f.title, &body)?;
                let note = format!("\n\n… Full v1 text in the document \"{name}\".");
                body.truncate(body.floor_char_boundary(MAX_NOTE - note.len()));
                body.push_str(&note);
                rows.documents.push(
                    json!({"id":Uuid::new_v4(),"feature_id":feature,"title":name,
                    "kind":"doc","revision":1,"body":doc,"retired":false,"frozen":false}),
                );
                overflow += 1;
            }
            rows.flags
                .push(json!({"id":id,"feature_id":feature,"title":f.title,
                "body":body,"resolved":f.resolved,"revision":1}));
            let status = if f.resolved { "resolved" } else { "open" };
            rows.items.push(
                json!({"id":id,"kind":"flag","source_id":f.id,"title":f.title,"status":status,
                "feature_id":f.feature_id,"parent_id":f.parent_id,"priority":f.priority,
                "created_date":f.created_date,"resolved_date":f.resolved_date}),
            );
        }
        let titles: HashMap<_, _> = self.documents.iter().map(|d| (d.id, &d.title)).collect();
        let mut checklists = BTreeMap::new();
        let mut positions = HashSet::new();
        self.tasks.sort_by_key(|t| (t.document_id, t.seq, t.id));
        for t in &self.tasks {
            if doc_features.get(&t.document_id) != Some(&Some(t.feature_id))
                || !title(&t.title)
                || !positions.insert((t.document_id, t.seq))
                || !(0..=MAX_ID).contains(&t.seq)
                || !bounded(&t.description, MAX_NOTE)
                || !bounded(&t.resolution_notes, MAX_NOTE)
                || !matches!(
                    t.status.as_str(),
                    "pending" | "in_progress" | "done" | "cancelled"
                )
                || !date(&t.completed_date)
            {
                return Err(bad(&format!(
                    "Invalid task #{}. Check the linked document and feature.",
                    t.id
                )));
            }
            let (id, _, body) = checklists.entry(t.document_id).or_insert_with(|| {
                let mut title = format!(
                    "Tasks from v1 document #{} · {}",
                    t.document_id, titles[&t.document_id]
                );
                let body = format!("# {title}\n");
                if title.len() > 240 {
                    title.truncate(title.floor_char_boundary(237));
                    title.push('…');
                }
                (Uuid::new_v4(), title, body)
            });
            let check = match t.status.as_str() {
                "done" => "[x] ",
                "cancelled" => "",
                _ => "[ ] ",
            };
            writeln!(
                body,
                "\n- {check}{} · {} (v1 task #{}, sequence {})",
                t.title, t.status, t.id, t.seq
            )
            .unwrap();
            if !t.description.is_empty() {
                writeln!(body, "\n{}", t.description).unwrap();
            }
            if !t.resolution_notes.is_empty() {
                writeln!(body, "\nResolution: {}", t.resolution_notes).unwrap();
            }
            if body.len() > MAX_DOC {
                return Err(bad(&format!(
                    "Checklist for document #{} exceeds 1 MiB.",
                    t.document_id
                )));
            }
            rows.items.push(json!({"id":id,"kind":"task","source_id":t.id,"title":t.title,"status":t.status,
                "feature_id":t.feature_id,"document_id":t.document_id,"seq":t.seq,"completed_date":t.completed_date}));
        }
        for (doc, (id, title, body)) in &checklists {
            rows.documents.push(
                json!({"id":id,"feature_id":features.link(doc_features[doc])?,
                "title":title,"kind":"doc",
                "revision":1,"body":body,"retired":false,"frozen":false}),
            );
        }
        if rows.items.is_empty() {
            return Err(bad(
                "No project knowledge in this export. Check the backup and selected project.",
            ));
        }
        if preview {
            for item in &mut rows.items {
                item["id"] = Value::Null;
            }
        }
        rows.items.sort_by(|a, b| {
            a["kind"]
                .as_str()
                .cmp(&b["kind"].as_str())
                .then(a["source_id"].as_i64().cmp(&b["source_id"].as_i64()))
        });
        rows.summary = json!({"source":self.source,"skipped":skipped,"activate":activate,
            "counts":{"streams":self.streams.len(),"features":self.features.len(),"blockers":self.blockers.len(),
                "documents":self.documents.len(),"frozen":self.documents.iter().filter(|d|d.frozen).count(),
                "retired":self.documents.iter().filter(|d|d.retired).count(),
                "drafts":self.documents.iter().filter(|d|!d.frozen&&!d.retired).count(),
                "decisions":self.decisions.len(),"superseded":superseded.len(),
                "flags":self.flags.len(),"open_flags":self.flags.iter().filter(|f|!f.resolved).count(),
                "tasks":self.tasks.len(),"unfinished_tasks":self.tasks.iter().filter(|t| matches!(t.status.as_str(),"pending"|"in_progress")).count(),
                "checklists":checklists.len(),"flag_documents":overflow,
                "crowded_features":context.values().filter(|(n,b)| *n>20 || *b>16384).count()}});
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(flags: Value) -> Vec<u8> {
        with(flags, json!([]))
    }

    fn with(flags: Value, decisions: Value) -> Vec<u8> {
        let skipped: serde_json::Map<_, _> = [
            "deleted_streams",
            "deleted_decisions",
            "deleted_flags",
            "system_flags",
            "skills",
            "links_to_deleted_streams",
            "links_to_deleted_decisions",
            "links_to_excluded_flags",
        ]
        .into_iter()
        .map(|k| (k.to_owned(), json!(0)))
        .collect();
        serde_json::to_vec(&json!({
            "format":"subfloor-v1-knowledge","version":1,
            "source":{"name":"Synthetic","sha256":"0".repeat(64)},"skipped":skipped,
            "streams":[],"features":[{"id":1,"stream_id":null,"title":"Feature","summary":"",
                "status":"next","sort_order":0}],
            "blockers":[],"documents":[],"decisions":decisions,"flags":flags,"tasks":[]}))
        .unwrap()
    }

    fn flag(id: i64, body: String, notes: &str) -> Value {
        json!({"id":id,"feature_id":1,"title":"Pasted log","body":body,"priority":"High",
            "resolved":true,"created_date":"2025-01-01","resolved_date":"2025-01-02",
            "resolution_notes":notes,"parent_id":null})
    }

    // Real v1 flags carry pasted logs past Next's 16 KiB flag limit.
    #[test]
    fn long_flag_keeps_full_text_in_a_linked_document() {
        let long = "log line é\n".repeat(2400);
        let Ok(rows) = decode(
            &file(json!([
                flag(7, long.clone(), "Fixed."),
                flag(8, "Short".into(), "")
            ])),
            false,
            false,
        ) else {
            panic!("valid synthetic export");
        };
        let body = rows.flags[0]["body"].as_str().unwrap();
        assert!(body.len() <= MAX_NOTE && body.starts_with("log line é\n"));
        assert!(body.ends_with("… Full v1 text in the document \"V1 flag #7 · Pasted log\"."));
        assert_eq!(rows.flags[1]["body"], "Short");
        assert_eq!(rows.documents.len(), 1);
        let doc = &rows.documents[0];
        assert_eq!(doc["title"], "V1 flag #7 · Pasted log");
        assert_eq!(doc["feature_id"], rows.features[0]["id"]);
        assert!(
            doc["body"]
                .as_str()
                .unwrap()
                .contains(&format!("{long}\n\nResolution: Fixed."))
        );
        assert_eq!(rows.summary["counts"]["flag_documents"], 1);
        assert_eq!(rows.summary["counts"]["documents"], 0);
        assert_eq!(rows.summary["counts"]["crowded_features"], 0);
        let huge = "x".repeat(MAX_DOC + 1);
        assert!(decode(&file(json!([flag(9, huge, "")])), false, true).is_err());
    }

    fn decision(id: i64, rationale: &str, supersedes: Option<i64>) -> Value {
        json!({"id":id,"feature_id":1,"document_id":null,"decision":format!("Rule {id}"),
            "rationale":rationale,"priority":"M","decision_date":"2025-01-01","supersedes":supersedes})
    }

    // A real project had a feature with 28 current decisions. Once active,
    // work on it is refused until they fit one run's 20 / 16 KiB budget.
    #[test]
    fn counts_features_with_more_decisions_than_a_run_takes() {
        let crowded = |decisions: Vec<Value>| {
            let Ok(rows) = decode(&with(json!([]), json!(decisions)), true, true) else {
                panic!("valid synthetic export");
            };
            rows.summary["counts"]["crowded_features"].clone()
        };
        let mut many: Vec<_> = (1..=20).map(|id| decision(id, "", None)).collect();
        assert_eq!(crowded(many.clone()), 0);
        many.push(decision(21, "", Some(1)));
        assert_eq!(
            crowded(many.clone()),
            0,
            "a superseded ruling is not current"
        );
        many.push(decision(22, "", None));
        assert_eq!(crowded(many), 1);
        let long = "r".repeat(9000);
        assert_eq!(
            crowded(vec![decision(1, &long, None), decision(2, &long, None)]),
            1
        );
    }
}
