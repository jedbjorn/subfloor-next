//! Closed, versioned schema. Reject malformed or extra data even if the
//! producer is a hand-edited copy, including missing nullable fields.
use super::{List, Rows, secrets};
use crate::{Api, ApiError, bad};
use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::{self, Write};
use std::marker::PhantomData;
use uuid::Uuid;

const MAX_ID: i64 = (1 << 53) - 1;
const MAX_DOC: usize = 1024 * 1024;
const MAX_NOTE: usize = 16 * 1024;
const MAX_TITLE: usize = 240;
// What Next's own skill editor takes.
const MAX_SKILL: usize = 8 * 1024;
const MAX_SKILL_NAME: usize = 63;
const MAX_DATE: usize = 1024;
// Room for Markdown in one document, leaving space for its heading and a
// pointer to the next part.
const ROOM: usize = MAX_DOC - 1024;
// What the exporter or this importer changed so a v1 value fits Next.
const CHANGES: [&str; 11] = [
    "empty",
    "shortened",
    "spaces",
    "renamed",
    "replaced",
    "as_text",
    "reset",
    "relinked",
    "moved",
    "split",
    "respelled",
];
const KINDS: [&str; 7] = [
    "stream", "feature", "document", "decision", "flag", "task", "skill",
];
/// Records an earlier import already brought here: their v1 kind and number,
/// and the Next record.
pub(super) type Known = HashMap<(String, i64), Uuid>;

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
    up_to(d, 10_000)
}
// Several changes can apply to one record, so this list may be longer.
fn changes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Conversion>, D::Error> {
    up_to(d, 100_000)
}
fn up_to<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
    max: usize,
) -> Result<Vec<T>, D::Error> {
    struct List<T>(PhantomData<T>, usize);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for List<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a list of knowledge records")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut rows = Vec::new();
            while let Some(row) = seq.next_element_seed(Object(PhantomData))? {
                if rows.len() == self.1 {
                    return Err(de::Error::custom("Too many records"));
                }
                rows.push(row);
            }
            Ok(rows)
        }
    }
    d.deserialize_seq(List(PhantomData, max))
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
    // Optional: files from earlier exporters, or with nothing to report,
    // have neither list.
    #[serde(default, deserialize_with = "list")]
    skills: Vec<Skill>,
    #[serde(default, deserialize_with = "changes")]
    conversions: Vec<Conversion>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Conversion {
    kind: String,
    id: i64,
    field: String,
    change: String,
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
    sort_order: i64,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Skill {
    id: i64,
    name: String,
    description: String,
    body: String,
}

struct Ids(HashMap<i64, Uuid>);
impl Ids {
    fn new(ids: impl Iterator<Item = i64>, kind: &str, known: &Known) -> Api<Self> {
        let mut map = HashMap::new();
        for id in ids {
            let here = known.get(&(kind.to_owned(), id)).copied();
            if !(1..=MAX_ID).contains(&id)
                || map.insert(id, here.unwrap_or_else(Uuid::new_v4)).is_some()
            {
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
// Long text has no field limit of its own: the 16 MiB file bounds it, and
// what does not fit a Next field moves to linked docs.
fn clean(value: &str) -> bool {
    !value.contains('\0')
}
fn title(value: &str) -> bool {
    bounded(value, MAX_TITLE) && !value.trim().is_empty()
}
fn date(value: &Option<String>) -> bool {
    value.as_ref().is_none_or(|v| bounded(v, MAX_DATE))
}
const TITLE: &str = "title must be 1 to 240 bytes";
// Name the record and what is wrong, never the text: it may be private.
fn invalid(kind: &str, id: i64, problem: &str) -> ApiError {
    bad(&format!(
        "v1 {kind} #{id}: {problem}. Export again with the current subfloor-v1-export, or fix that record in the reviewed copy."
    ))
}
fn need(ok: bool, kind: &str, id: i64, problem: &str) -> Api<()> {
    if ok {
        Ok(())
    } else {
        Err(invalid(kind, id, problem))
    }
}
// A title within Next's limit, ending with an ellipsis when cut.
fn shorten(text: &str, room: usize) -> String {
    if text.len() <= room {
        return text.to_owned();
    }
    let mut cut = text[..text.floor_char_boundary(room - '…'.len_utf8())].to_owned();
    cut.push('…');
    cut
}
fn part_title(name: &str, part: usize, parts: usize) -> String {
    if parts == 1 {
        return shorten(name, MAX_TITLE);
    }
    let suffix = format!(" (part {part} of {parts})");
    shorten(name, MAX_TITLE - suffix.len()) + &suffix
}
// Next names a skill with lowercase letters, digits and hyphens.
fn skill_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let start = out.find(|c: char| c.is_ascii_lowercase());
    let mut out = start.map_or(String::new(), |at| out.split_off(at));
    out.truncate(MAX_SKILL_NAME);
    out.truncate(out.trim_end_matches('-').len());
    out
}
// Markdown in parts that fit one document, split at a line break where one
// is near. Every part is a slice of the text, so nothing is lost.
fn pages(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while rest.len() > ROOM {
        let mut end = rest.floor_char_boundary(ROOM);
        if let Some(line) = rest[..end].rfind('\n').filter(|&at| at >= end / 2) {
            end = line + 1;
        }
        parts.push(&rest[..end]);
        rest = &rest[end..];
    }
    parts.push(rest);
    parts
}
fn next_part(title: &str) -> String {
    format!("\n\n… Continued in \"{title}\".")
}

#[derive(Default)]
struct Changes(HashMap<(String, i64), Vec<String>>);
impl Changes {
    fn add(&mut self, kind: &str, id: i64, field: &str, change: &str) {
        let list = self.0.entry((kind.to_owned(), id)).or_default();
        let entry = format!("{field}:{change}");
        if !list.contains(&entry) {
            list.push(entry);
        }
    }
}

impl Rows {
    // Next keeps a flag, purpose, summary or decision within 16 KiB, and a
    // skill within 8. Keep the complete text in linked docs, noted as this
    // record's own. Return the shortened field and the number of docs added.
    fn linked(
        &mut self,
        of: (&'static str, i64),
        feature: Option<Uuid>,
        name: &str,
        text: &str,
        limit: usize,
    ) -> (String, usize) {
        let parts = pages(text);
        let titles: Vec<_> = (1..=parts.len())
            .map(|n| part_title(name, n, parts.len()))
            .collect();
        for (n, part) in parts.iter().enumerate() {
            let more = titles.get(n + 1).map(|t| next_part(t)).unwrap_or_default();
            let id = Uuid::new_v4();
            self.owned.entry(of).or_default().push(id);
            self.documents
                .push(json!({"id":id,"feature_id":feature,"title":titles[n],
                "kind":"doc","revision":1,"body":format!("# {}\n\n{part}\n{more}", titles[n]),
                "retired":false,"frozen":false}));
        }
        let note = if parts.len() == 1 {
            format!("\n\n… Full v1 text in the document \"{}\".", titles[0])
        } else {
            format!(
                "\n\n… Full v1 text in {} documents, starting with \"{}\".",
                parts.len(),
                titles[0]
            )
        };
        let mut short = text[..text.floor_char_boundary(limit - note.len())].to_owned();
        short.push_str(&note);
        (short, parts.len())
    }
}

pub(super) fn decode(bytes: &[u8], activate: bool, preview: bool, known: &Known) -> Api<Rows> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let parsed = object::<File, _>(&mut de).and_then(|input| de.end().map(|_| input));
    // Never reflect the offending text or field names back to logs or UI.
    let input = parsed.map_err(|e| bad(&format!(
        "Invalid v1 knowledge file at line {}, column {}. Check the export format, required fields and 10,000 row limit per list.",
        e.line(), e.column()
    )))?;
    input.prepare(activate, preview, known)
}

impl File {
    fn prepare(mut self, activate: bool, preview: bool, known: &Known) -> Api<Rows> {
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
        let streams = Ids::new(self.streams.iter().map(|s| s.id), "stream", known)?;
        let features = Ids::new(self.features.iter().map(|s| s.id), "feature", known)?;
        let documents = Ids::new(self.documents.iter().map(|s| s.id), "document", known)?;
        let decisions = Ids::new(self.decisions.iter().map(|s| s.id), "decision", known)?;
        let flags = Ids::new(self.flags.iter().map(|s| s.id), "flag", known)?;
        let tasks = Ids::new(self.tasks.iter().map(|s| s.id), "task", known)?;
        let skills = Ids::new(self.skills.iter().map(|s| s.id), "skill", known)?;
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
        // The exporter's changes, checked against the records they describe.
        let mut changes = Changes::default();
        for c in &self.conversions {
            let ids = [
                &streams, &features, &documents, &decisions, &flags, &tasks, &skills,
            ];
            let known = KINDS
                .iter()
                .position(|k| *k == c.kind)
                .is_some_and(|n| ids[n].0.contains_key(&c.id));
            if !known
                || !CHANGES.contains(&c.change.as_str())
                || c.field.is_empty()
                || c.field.len() > 32
                || !c.field.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            {
                return Err(bad(
                    "Invalid change list in the knowledge file. Export it again.",
                ));
            }
            changes.add(&c.kind, c.id, &c.field, &c.change);
        }

        let superseded: HashSet<_> = self.decisions.iter().filter_map(|d| d.supersedes).collect();
        let current = self.decisions.len() - superseded.len();
        if current > 5_000 {
            return Err(bad(&format!(
                "This file has {current} current decisions. Next takes up to 5,000 in one import. Retire or supersede some in v1 and export again."
            )));
        }
        let mut rows = Rows::default();
        let mut names = HashSet::new();
        for s in &self.streams {
            let check = |ok, problem| need(ok, "stream", s.id, problem);
            check(title(&s.name), "name must be 1 to 240 bytes")?;
            check(
                names.insert(s.name.trim().to_lowercase()),
                "name repeats another stream's name",
            )?;
            check(
                clean(&s.purpose) && clean(&s.standing),
                "purpose or standing holds a NUL character",
            )?;
            check(
                matches!(s.status.as_str(), "active" | "inactive" | "paused"),
                "status must be active, inactive or paused",
            )?;
            let mut purpose = s.purpose.clone();
            if s.status != "active" {
                write!(purpose, "\n\nV1 status: {}", s.status).unwrap();
            }
            if !s.standing.is_empty() {
                write!(purpose, "\n\nV1 standing (reference):\n{}", s.standing).unwrap();
            }
            if purpose.len() > MAX_NOTE {
                let docs;
                (purpose, docs) = rows.linked(
                    ("stream", s.id),
                    None,
                    &format!("V1 stream #{} · {}", s.id, s.name),
                    &purpose,
                    MAX_NOTE,
                );
                rows.extra += docs;
                changes.add("stream", s.id, "purpose", "moved");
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
            let check = |ok, problem| need(ok, "feature", f.id, problem);
            check(title(&f.title), TITLE)?;
            check(clean(&f.summary), "summary holds a NUL character")?;
            check(
                matches!(
                    f.status.as_str(),
                    "brainstorm"
                        | "in_progress"
                        | "next"
                        | "near_term"
                        | "long_term"
                        | "shipped"
                        | "retired"
                ),
                "status is not a roadmap horizon",
            )?;
            check(
                (-MAX_ID..=MAX_ID).contains(&f.sort_order),
                "sort order is out of range",
            )?;
            let id = features.get(f.id)?;
            let mut summary = f.summary.clone();
            if summary.len() > MAX_NOTE {
                let docs;
                (summary, docs) = rows.linked(
                    ("feature", f.id),
                    Some(id),
                    &format!("V1 feature #{} · {}", f.id, f.title),
                    &summary,
                    MAX_NOTE,
                );
                rows.extra += docs;
                changes.add("feature", f.id, "summary", "moved");
            }
            rows.features.push(
                json!({"id":id,"stream_id":streams.link(f.stream_id)?,"title":f.title,
                "summary":summary,"criteria":"","status":f.status,"revision":1}),
            );
            rows.items.push(json!({"id":id,"kind":"feature","source_id":f.id,"title":f.title,"status":f.status,
                "stream_id":f.stream_id,"sort_order":f.sort_order,"blockers":blockers.remove(&f.id).unwrap_or_default()}));
        }
        let mut doc_features = HashMap::new();
        let mut lineages = HashSet::new();
        for d in &self.documents {
            let check = |ok, problem| need(ok, "document", d.id, problem);
            check(title(&d.title), TITLE)?;
            check(clean(&d.body), "text holds a NUL character")?;
            check(
                matches!(d.kind.as_str(), "spec" | "doc"),
                "kind must be spec or doc",
            )?;
            check(
                (-MAX_ID..=MAX_ID).contains(&d.seq),
                "sequence is out of range",
            )?;
            check(
                d.feature_id.is_none() || lineages.insert((d.feature_id, &d.kind, d.seq)),
                "sequence repeats another document's in the same feature",
            )?;
            check(
                date(&d.frozen_date) && date(&d.retired_date),
                "a date is over 1 KiB",
            )?;
            check(
                d.superseded_by.is_none() || d.retired,
                "has a successor but is not retired",
            )?;
            let id = documents.get(d.id)?;
            let feature = features.link(d.feature_id)?;
            doc_features.insert(d.id, d.feature_id);
            // Next edits and renders one document within 1 MiB. Longer v1
            // Markdown continues in numbered parts with the same state.
            let parts = pages(&d.body);
            let titles: Vec<_> = (1..=parts.len())
                .map(|n| part_title(&d.title, n, parts.len()))
                .collect();
            let more = |n: usize| titles.get(n + 1).map(|t| next_part(t)).unwrap_or_default();
            rows.documents.push(json!({"id":id,"feature_id":feature,"title":titles[0],"kind":d.kind,
                "revision":1,"body":format!("{}{}", parts[0], more(0)),"retired":d.retired,"frozen":d.frozen}));
            for (n, part) in parts.iter().enumerate().skip(1) {
                let more_id = Uuid::new_v4();
                rows.owned
                    .entry(("document", d.id))
                    .or_default()
                    .push(more_id);
                rows.documents.push(json!({"id":more_id,"feature_id":feature,"title":titles[n],
                    "kind":"doc","revision":1,"body":format!("# {}\n\n{part}{}", titles[n], more(n)),
                    "retired":d.retired,"frozen":d.frozen}));
            }
            if parts.len() > 1 {
                rows.extra += parts.len() - 1;
                changes.add("document", d.id, "body", "split");
            }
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
            let check = |ok, problem| need(ok, "decision", d.id, problem);
            check(!d.decision.trim().is_empty(), "text is empty")?;
            check(
                clean(&d.decision) && clean(&d.rationale),
                "text or rationale holds a NUL character",
            )?;
            check(
                matches!(d.priority.as_str(), "M" | "m"),
                "priority must be M or m",
            )?;
            check(bounded(&d.decision_date, MAX_DATE), "date is over 1 KiB")?;
            documents.link(d.document_id)?;
            let doc_feature = d.document_id.and_then(|id| doc_features[&id]);
            // v1 stores both links without comparing them. The named
            // feature wins; the document link stays in the receipt.
            if d.feature_id.is_some() && doc_feature.is_some() && doc_feature != d.feature_id {
                changes.add("decision", d.id, "feature_id", "relinked");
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
            if body.len() > MAX_NOTE {
                let docs;
                (body, docs) = rows.linked(
                    ("decision", d.id),
                    feature,
                    &format!("V1 decision #{}", d.id),
                    &body,
                    MAX_NOTE,
                );
                rows.extra += docs;
                changes.add("decision", d.id, "decision", "moved");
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
            let check = |ok, problem| need(ok, "flag", f.id, problem);
            check(title(&f.title), TITLE)?;
            check(
                clean(&f.body) && clean(&f.resolution_notes),
                "text or resolution notes hold a NUL character",
            )?;
            check(
                matches!(f.priority.as_str(), "High" | "Medium" | "Low"),
                "priority must be High, Medium or Low",
            )?;
            check(
                bounded(&f.created_date, MAX_DATE) && date(&f.resolved_date),
                "a date is over 1 KiB",
            )?;
            let id = flags.get(f.id)?;
            let feature = features.link(f.feature_id)?;
            let mut body = f.body.clone();
            if !f.resolution_notes.is_empty() {
                write!(body, "\n\nResolution: {}", f.resolution_notes).unwrap();
            }
            if body.len() > MAX_NOTE {
                // v1 flags can hold pasted logs. Next edits a flag within
                // 16 KiB, so the complete text moves to a linked document.
                let docs;
                (body, docs) = rows.linked(
                    ("flag", f.id),
                    feature,
                    &format!("V1 flag #{} · {}", f.id, f.title),
                    &body,
                    MAX_NOTE,
                );
                overflow += docs;
                changes.add("flag", f.id, "body", "moved");
            }
            rows.flags
                .push(json!({"id":id,"feature_id":feature,"title":f.title,
                "body":body,"resolved":f.resolved,"revision":1,
                "priority":f.priority.to_lowercase()}));
            let status = if f.resolved { "resolved" } else { "open" };
            rows.items.push(
                json!({"id":id,"kind":"flag","source_id":f.id,"title":f.title,"status":status,
                "feature_id":f.feature_id,"parent_id":f.parent_id,"priority":f.priority,
                "created_date":f.created_date,"resolved_date":f.resolved_date}),
            );
        }
        let mut flagged = Vec::new();
        let mut names = HashSet::new();
        for s in &self.skills {
            let check = |ok, problem| need(ok, "skill", s.id, problem);
            check(title(&s.name), "name must be 1 to 240 bytes")?;
            check(!s.body.trim().is_empty(), "text is empty")?;
            check(
                clean(&s.description) && clean(&s.body),
                "description or text holds a NUL character",
            )?;
            // A skill goes into prompts as it is. One with a likely secret
            // stays in v1: fix it there and export again.
            let found = secrets::kinds(&format!("{}\n{}", s.description, s.body));
            if !found.is_empty() {
                flagged.push(json!({"source_id":s.id,"title":s.name,"kinds":found}));
                continue;
            }
            let id = skills.get(s.id)?;
            let mut name = skill_name(&s.name);
            if name.is_empty() || crate::skills::bundled(&name) || names.contains(&name) {
                let suffix = format!("-v1-{}", s.id);
                name.truncate(MAX_SKILL_NAME - suffix.len());
                name = format!("{}{suffix}", if name.is_empty() { "skill" } else { &name });
            }
            names.insert(name.clone());
            if name != s.name {
                changes.add("skill", s.id, "name", "respelled");
            }
            let description = s
                .description
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let mut line = shorten(&description, MAX_TITLE);
            if line.is_empty() {
                line = "From v1".into();
            }
            let mut body = s.body.trim().to_owned();
            if line != description && !description.is_empty() {
                changes.add("skill", s.id, "description", "shortened");
                body = format!("{description}\n\n{body}");
            }
            if body.len() > MAX_SKILL {
                let docs;
                (body, docs) = rows.linked(
                    ("skill", s.id),
                    None,
                    &format!("V1 skill #{} · {}", s.id, s.name),
                    &body,
                    MAX_SKILL,
                );
                rows.extra += docs;
                changes.add("skill", s.id, "body", "moved");
            }
            // Off until a person has read it and turns it on.
            rows.skills
                .push(json!({"id":id,"name":name,"description":line,"body":body,
                "trigger":"manual","enabled":false,"everyone":true,"revision":1}));
            rows.items.push(
                json!({"id":id,"kind":"skill","source_id":s.id,"title":s.name,"status":"off"}),
            );
        }
        let titles: HashMap<_, _> = self.documents.iter().map(|d| (d.id, &d.title)).collect();
        // Per source document: checklist title, Markdown, and where each
        // task's entry starts, so a split list still links every task.
        let mut checklists = BTreeMap::<i64, (String, String, Vec<(usize, usize, i64)>)>::new();
        let mut positions = HashSet::new();
        self.tasks.sort_by_key(|t| (t.document_id, t.seq, t.id));
        for t in &self.tasks {
            let check = |ok, problem| need(ok, "task", t.id, problem);
            check(
                doc_features.contains_key(&t.document_id),
                "document is not in the file",
            )?;
            features.get(t.feature_id)?;
            check(title(&t.title), TITLE)?;
            check(
                (-MAX_ID..=MAX_ID).contains(&t.seq),
                "sequence is out of range",
            )?;
            check(
                positions.insert((t.document_id, t.seq)),
                "sequence repeats another task's in the same document",
            )?;
            check(
                clean(&t.description) && clean(&t.resolution_notes),
                "description or resolution notes hold a NUL character",
            )?;
            check(
                matches!(
                    t.status.as_str(),
                    "pending" | "in_progress" | "done" | "cancelled"
                ),
                "status must be pending, in_progress, done or cancelled",
            )?;
            check(date(&t.completed_date), "completion date is over 1 KiB")?;
            // v1 stores both links without comparing them. The checklist
            // follows the document; the task's feature stays in the receipt.
            if doc_features[&t.document_id] != Some(t.feature_id) {
                changes.add("task", t.id, "feature_id", "relinked");
            }
            let (_, body, starts) = checklists.entry(t.document_id).or_insert_with(|| {
                let title = format!(
                    "Tasks from v1 document #{} · {}",
                    t.document_id, titles[&t.document_id]
                );
                let body = format!("# {title}\n");
                (title, body, Vec::new())
            });
            starts.push((rows.items.len(), body.len(), t.id));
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
            rows.items.push(json!({"id":null,"kind":"task","source_id":t.id,"title":t.title,"status":t.status,
                "feature_id":t.feature_id,"document_id":t.document_id,"seq":t.seq,"completed_date":t.completed_date}));
        }
        let mut lists = 0;
        for (doc, (title, body, starts)) in &checklists {
            let feature = features.link(doc_features[doc])?;
            let parts = pages(body);
            let names: Vec<_> = (1..=parts.len())
                .map(|n| part_title(title, n, parts.len()))
                .collect();
            let mut ids = Vec::new();
            let mut end = 0;
            for (n, part) in parts.iter().enumerate() {
                let id = Uuid::new_v4();
                let more = names.get(n + 1).map(|t| next_part(t)).unwrap_or_default();
                // The first part already starts with the list's heading.
                let head = if n == 0 {
                    String::new()
                } else {
                    format!("# {}\n", names[n])
                };
                rows.documents.push(json!({"id":id,"feature_id":feature,"title":names[n],"kind":"doc",
                    "revision":1,"body":format!("{head}{part}{more}"),"retired":false,"frozen":false}));
                end += part.len();
                ids.push((end, id));
            }
            for (item, start, _) in starts {
                let part = ids.partition_point(|(end, _)| end <= start);
                rows.items[*item]["id"] = json!(ids[part].1);
            }
            if parts.len() > 1 {
                changes.add("document", *doc, "tasks", "split");
            }
            lists += parts.len();
            let ends = starts.iter().skip(1).map(|s| s.1).chain([body.len()]);
            rows.lists.push(List {
                document: *doc,
                docs: ids.iter().map(|(_, id)| *id).collect(),
                entries: starts
                    .iter()
                    .zip(ends)
                    .map(|((_, start, task), end)| (*task, body[*start..end].to_owned()))
                    .collect(),
            });
        }
        if rows.items.is_empty() {
            return Err(bad(
                "No project knowledge in this export. Check the backup and selected project.",
            ));
        }
        let mut changed = 0;
        for item in &mut rows.items {
            let key = (
                item["kind"].as_str().unwrap().to_owned(),
                item["source_id"].as_i64().unwrap(),
            );
            if let Some(mut list) = changes.0.remove(&key) {
                list.sort();
                item["changes"] = json!(list);
                changed += 1;
            }
        }
        rows.items.sort_by(|a, b| {
            a["kind"]
                .as_str()
                .cmp(&b["kind"].as_str())
                .then(a["source_id"].as_i64().cmp(&b["source_id"].as_i64()))
        });
        rows.summary = json!({"source":self.source,"skipped":skipped,"activate":activate,"flagged_skills":flagged,
            "counts":{"streams":self.streams.len(),"features":self.features.len(),"blockers":self.blockers.len(),
                "documents":self.documents.len(),"frozen":self.documents.iter().filter(|d|d.frozen).count(),
                "retired":self.documents.iter().filter(|d|d.retired).count(),
                "drafts":self.documents.iter().filter(|d|!d.frozen&&!d.retired).count(),
                "decisions":self.decisions.len(),"superseded":superseded.len(),
                "flags":self.flags.len(),"open_flags":self.flags.iter().filter(|f|!f.resolved).count(),
                "skills":rows.skills.len(),"tasks":self.tasks.len(),"unfinished_tasks":self.tasks.iter().filter(|t| matches!(t.status.as_str(),"pending"|"in_progress")).count(),
                "checklists":lists,"flag_documents":overflow,"extra_documents":rows.extra,"changed":changed,
                "crowded_features":context.values().filter(|(n,b)| *n>20 || *b>16384).count()}});
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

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
            &Known::new(),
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
        assert_eq!(rows.summary["counts"]["changed"], 1);
        let flag_item = rows.items.iter().find(|i| i["kind"] == "flag").unwrap();
        assert_eq!(flag_item["changes"], json!(["body:moved"]));
        // Past Next's 1 MiB document limit, the text continues in parts.
        let huge = "log line ü\n".repeat(MAX_DOC / 8);
        let Ok(rows) = decode(
            &file(json!([flag(9, huge.clone(), "")])),
            false,
            true,
            &Known::new(),
        ) else {
            panic!("a long flag is kept, not refused");
        };
        assert_eq!(rows.summary["counts"]["flag_documents"], 2);
        let parts: Vec<_> = rows
            .documents
            .iter()
            .map(|d| d["body"].as_str().unwrap())
            .collect();
        assert!(parts.iter().all(|b| b.len() <= MAX_DOC));
        assert!(parts[0].starts_with("# V1 flag #9 · Pasted log (part 1 of 2)\n\n"));
        assert!(parts[0].ends_with("… Continued in \"V1 flag #9 · Pasted log (part 2 of 2)\"."));
        let joined: String = parts
            .iter()
            .map(|b| {
                let text = &b[b.find("\n\n").unwrap() + 2..];
                let text = text.split("\n\n… Continued").next().unwrap();
                text.strip_suffix('\n').unwrap()
            })
            .collect();
        assert_eq!(joined, huge);
    }

    fn task(id: i64, feature: i64, document: i64, title: &str, description: String) -> Value {
        json!({"id":id,"feature_id":feature,"document_id":document,"seq":id,"title":title,
            "description":description,"status":"pending","completed_date":null,"resolution_notes":""})
    }

    // v1 has no limits of its own. What does not fit one Next record is
    // kept in numbered parts, every task still links to its list, and each
    // change is listed on the record it touched.
    #[test]
    fn long_v1_text_is_split_without_loss() {
        let mut input: Value = serde_json::from_slice(&file(json!([]))).unwrap();
        input["features"].as_array_mut().unwrap().push(
            json!({"id":2,"stream_id":null,"title":"Other","summary":"s".repeat(MAX_NOTE + 1),
                "status":"next","sort_order":-5}),
        );
        let body = "spec line\n".repeat(MAX_DOC / 4);
        input["documents"] = json!([{"id":3,"feature_id":1,"kind":"spec","seq":0,"title":"Long spec",
            "body":body,"frozen":true,"frozen_date":null,"retired":false,"retired_date":null,"superseded_by":null}]);
        let long = "step\n".repeat(120_000);
        input["tasks"] = json!([
            task(1, 1, 3, "First", long.clone()),
            task(2, 1, 3, "Second", long.clone()),
            task(3, 2, 3, "Elsewhere", String::new()),
        ]);
        input["conversions"] = json!([{"kind":"task","id":1,"field":"title","change":"shortened"}]);
        let Ok(rows) = decode(
            &serde_json::to_vec(&input).unwrap(),
            false,
            false,
            &Known::new(),
        ) else {
            panic!("valid synthetic export");
        };
        let docs = &rows.documents;
        assert!(
            docs.iter()
                .all(|d| d["body"].as_str().unwrap().len() <= MAX_DOC)
        );
        let spec: Vec<_> = docs
            .iter()
            .filter(|d| d["title"].as_str().unwrap().starts_with("Long spec"))
            .collect();
        assert_eq!(spec.len(), 3);
        assert!(spec.iter().all(|d| d["frozen"] == true));
        assert_eq!(spec[0]["kind"], "spec");
        assert_eq!(spec[0]["title"], "Long spec (part 1 of 3)");
        let summary = docs
            .iter()
            .find(|d| d["title"] == "V1 feature #2 · Other")
            .unwrap();
        assert!(
            summary["body"]
                .as_str()
                .unwrap()
                .contains(&"s".repeat(MAX_NOTE + 1))
        );
        assert!(rows.features[1]["summary"].as_str().unwrap().len() <= MAX_NOTE);
        let lists: Vec<_> = docs
            .iter()
            .filter(|d| d["title"].as_str().unwrap().starts_with("Tasks from v1"))
            .collect();
        assert_eq!(lists.len(), 2);
        let task_ids: Vec<_> = rows
            .items
            .iter()
            .filter(|i| i["kind"] == "task")
            .map(|i| i["id"].clone())
            .collect();
        assert_eq!(task_ids[0], lists[0]["id"]);
        assert_eq!(
            task_ids[1], lists[0]["id"],
            "the entry starts in the first part"
        );
        assert_eq!(task_ids[2], lists[1]["id"]);
        let changes = |kind: &str, id: i64| {
            rows.items
                .iter()
                .find(|i| i["kind"] == kind && i["source_id"] == id)
                .unwrap()["changes"]
                .clone()
        };
        assert_eq!(changes("document", 3), json!(["body:split", "tasks:split"]));
        assert_eq!(changes("feature", 2), json!(["summary:moved"]));
        assert_eq!(changes("task", 1), json!(["title:shortened"]));
        assert_eq!(changes("task", 3), json!(["feature_id:relinked"]));
        assert_eq!(rows.summary["counts"]["changed"], 4);
        assert_eq!(rows.summary["counts"]["checklists"], 2);
        assert_eq!(rows.summary["counts"]["extra_documents"], 3);
        let bad = |change: Value| {
            let mut copy = input.clone();
            copy["conversions"] = json!([change]);
            decode(
                &serde_json::to_vec(&copy).unwrap(),
                false,
                true,
                &Known::new(),
            )
            .is_err()
        };
        assert!(bad(
            json!({"kind":"task","id":9,"field":"title","change":"empty"})
        ));
        assert!(bad(
            json!({"kind":"task","id":1,"field":"title","change":"lost"})
        ));
        assert!(bad(
            json!({"kind":"task","id":1,"field":"Title","change":"empty"})
        ));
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
            let Ok(rows) = decode(
                &with(json!([]), json!(decisions)),
                true,
                true,
                &Known::new(),
            ) else {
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
