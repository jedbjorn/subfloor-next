//! What an audit found: one row for one value in one repository. The value
//! itself is never kept. A row has places, a kind and a keyed digest, or the
//! vault entry it belongs to.
use super::Audit;
use crate::{
    App,
    changes::{About, What},
    github::boundary::{Checker, Mark},
    vault::scrub::REDACTED,
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::types::Json;
use std::{collections::HashSet, ops::Range};
use uuid::Uuid;

/// Places kept of one value. The rest is a number.
const PLACES: usize = 20;

/// Where a value stands, in words that hold no value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Place {
    pub place: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// `place` is the whole path of a file in that commit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub file: bool,
}

impl Place {
    /// The same place in a later audit is not news. An edited text is.
    fn identity(&self, stamp: &str) -> String {
        let commit = self.commit.as_deref().unwrap_or_default();
        let url = self.url.as_deref().unwrap_or_default();
        let parts = format!(
            "{}\0{:?}\0{commit}\0{url}\0{stamp}",
            self.place,
            self.line.unwrap_or_default()
        );
        format!("{:x}", Sha256::digest(parts))[..16].to_owned()
    }

    /// Where it is on GitHub.
    fn link(&self, repository: &str) -> Option<String> {
        let Some(commit) = &self.commit else {
            return self.url.clone();
        };
        let base = format!("https://github.com/{repository}");
        if !self.file {
            return Some(format!("{base}/commit/{commit}"));
        }
        let mut url = reqwest::Url::parse(&base).ok()?;
        url.path_segments_mut()
            .ok()?
            .extend(["blob", commit])
            .extend(self.place.split('/'));
        let line = self.line.map(|n| format!("#L{n}")).unwrap_or_default();
        Some(format!("{url}{line}"))
    }
}

/// One value at one place.
pub(super) struct Found {
    pub mark: Mark,
    pub place: Place,
    /// What the text there was, where no commit says it.
    pub stamp: String,
}

/// What the model made of a value.
pub(super) struct Judged {
    pub why: String,
    pub real: bool,
}

/// What kind of thing it is, for what to do about it.
fn group(kind: &str) -> &'static str {
    match kind {
        "address" | "machine name" | "network address" | "network" | "port" => "address",
        "person" | "email address" | "account" | "home folder" | "customer" | "private project"
        | "internal note" | "internal link" => "person",
        "wrong attribution" => "attribution",
        kind if kind == crate::github::boundary::private::WORD => "person",
        _ => "key",
    }
}

/// Keep what the fixed checks found.
pub(super) async fn store(app: &App, audit: &Audit, began: &str, found: Vec<Found>) -> Result<()> {
    if found.is_empty() {
        return Ok(());
    }
    let mut values: Vec<(Mark, Vec<(Place, String)>)> = Vec::new();
    for f in found {
        let same = |m: &Mark| (m.entry, &m.digest) == (f.mark.entry, &f.mark.digest);
        match values.iter_mut().find(|(mark, _)| same(mark)) {
            Some((_, places)) => places.push((f.place, f.stamp)),
            None => values.push((f.mark, vec![(f.place, f.stamp)])),
        }
    }
    for (mark, places) in values {
        put(app, audit, began, &mark, &places, None).await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Kept {
    id: Uuid,
    places: Json<Vec<Place>>,
    seen: Vec<String>,
    why: Option<String>,
    real: Option<bool>,
    status: String,
    /// Settled before this audit collected.
    earlier: bool,
}

/// Serialize finding writes even when the row for a value does not exist yet.
async fn lock(tx: &mut sqlx::PgTransaction<'_>, project: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('leak_findings:'||$1::uuid::text,0))",
    )
    .bind(project)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Add places and a judgement to the row of one value.
pub(super) async fn put(
    app: &App,
    audit: &Audit,
    began: &str,
    mark: &Mark,
    places: &[(Place, String)],
    judged: Option<Judged>,
) -> Result<()> {
    // What the server knows is no matter of opinion.
    let firm = mark.entry.is_some() || mark.detail;
    let judged = judged.filter(|j| j.real || !firm);
    let mut tx = app.db.begin().await?;
    lock(&mut tx, audit.project_id).await?;
    let kept = sqlx::query_as::<_, Kept>(
        "SELECT id,places,seen,why,real,status,coalesce(settled_at<$5::timestamptz,false) AS earlier FROM leak_findings
         WHERE project_id=$1 AND repository=lower($2) AND digest IS NOT DISTINCT FROM $3
           AND entry_id IS NOT DISTINCT FROM $4 FOR UPDATE",
    )
    .bind(audit.project_id)
    .bind(&audit.repository)
    .bind(&mark.digest)
    .bind(mark.entry)
    .bind(began)
    .fetch_optional(&mut *tx)
    .await?;
    let new = kept.is_none();
    let mut row = kept.unwrap_or_else(|| Kept {
        id: Uuid::new_v4(),
        places: Json(Vec::new()),
        seen: Vec::new(),
        why: None,
        real: None,
        status: "open".into(),
        earlier: false,
    });
    let known: HashSet<String> = row.seen.iter().cloned().collect();
    let mut fresh = Vec::new();
    let mut listed = HashSet::new();
    for (place, stamp) in places {
        let identity = place.identity(stamp);
        if !known.contains(&identity) && listed.insert(identity.clone()) {
            row.seen.push(identity);
            fresh.push(place.clone());
        }
    }
    // Done is done, until the value stands in something published later.
    let again = row.status == "done" && row.earlier && !fresh.is_empty();
    fresh.append(&mut row.places.0);
    fresh.truncate(PLACES);
    if firm {
        row.real = row.real.filter(|real| *real);
    }
    if let Some(judged) = judged {
        if row.why.is_none() || judged.real && row.real != Some(true) {
            row.why = Some(judged.why);
        }
        row.real = Some(judged.real || row.real == Some(true));
    }
    sqlx::query(
        "INSERT INTO leak_findings(id,project_id,repository,digest,entry_id,kind,places,seen,why,real,audits)
         VALUES ($1,$2,lower($3),$4,$5,$6,$7,$8,$9,$10,ARRAY[$11::uuid])
         ON CONFLICT (id) DO UPDATE SET places=$7,seen=$8,why=$9,real=$10,
            audits=CASE WHEN $11=ANY(leak_findings.audits) THEN leak_findings.audits ELSE leak_findings.audits||$11::uuid END,
            status=CASE WHEN $12 THEN 'open' ELSE leak_findings.status END,
            settled_by=CASE WHEN NOT $12 THEN leak_findings.settled_by END,
            settled_at=CASE WHEN NOT $12 THEN leak_findings.settled_at END,
            opened_at=CASE WHEN $12 THEN now() ELSE leak_findings.opened_at END",
    )
    .bind(row.id)
    .bind(audit.project_id)
    .bind(&audit.repository)
    .bind(&mark.digest)
    .bind(mark.entry)
    .bind(mark.kind.as_deref().unwrap_or("vault value"))
    .bind(Json(&fresh))
    .bind(&row.seen)
    .bind(&row.why)
    .bind(row.real)
    .bind(audit.id)
    .bind(again)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if new || again {
        app.changed_in(What::project(audit.project_id).on(About::Attention));
    }
    Ok(())
}

/// Whether this value has a row.
pub(super) async fn known(app: &App, audit: &Audit, mark: &Mark) -> Result<bool> {
    let known = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM leak_findings WHERE project_id=$1 AND repository=lower($2)
            AND digest IS NOT DISTINCT FROM $3 AND entry_id IS NOT DISTINCT FROM $4)",
    )
    .bind(audit.project_id)
    .bind(&audit.repository)
    .bind(&mark.digest)
    .bind(mark.entry)
    .fetch_one(&app.db)
    .await?;
    Ok(known)
}

/// The digests of everything found in this repository, to recognise a value
/// that is no longer known.
pub(super) async fn digests(app: &App, audit: &Audit) -> Result<HashSet<String>> {
    let found: Vec<String> = sqlx::query_scalar(
        "SELECT digest FROM leak_findings WHERE project_id=$1 AND repository=lower($2) AND digest IS NOT NULL",
    )
    .bind(audit.project_id)
    .bind(&audit.repository)
    .fetch_all(&app.db)
    .await?;
    Ok(found.into_iter().collect())
}

/// Take a value the model just found out of everything kept so far: names of
/// files, reasons, and the names of what was not read.
pub(super) async fn forget(app: &App, audit: &Audit, value: &str) -> Result<()> {
    let mut tx = app.db.begin().await?;
    lock(&mut tx, audit.project_id).await?;
    let rows: Vec<(Uuid, Json<Vec<Place>>, Option<String>)> = sqlx::query_as(
        "SELECT id,places,why FROM leak_findings WHERE project_id=$1 AND repository=lower($2)",
    )
    .bind(audit.project_id)
    .bind(&audit.repository)
    .fetch_all(&mut *tx)
    .await?;
    for (id, Json(places), why) in rows {
        let clean: Vec<_> = places.iter().map(|p| cleaned(p, value)).collect();
        let reason = why.as_deref().map(|why| without(why, value));
        if clean != places || reason != why {
            sqlx::query("UPDATE leak_findings SET places=$2,why=$3 WHERE id=$1")
                .bind(id)
                .bind(Json(clean))
                .bind(reason)
                .execute(&mut *tx)
                .await?;
        }
    }
    let skipped: Option<Value> =
        sqlx::query_scalar("SELECT skipped FROM leak_audits WHERE id=$1 FOR UPDATE")
            .bind(audit.id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(mut skipped) = skipped {
        let before = skipped.clone();
        for why in skipped
            .as_object_mut()
            .into_iter()
            .flat_map(|m| m.values_mut())
        {
            for name in why["names"].as_array_mut().into_iter().flatten() {
                *name = json!(without(name.as_str().unwrap_or_default(), value));
            }
        }
        if skipped != before {
            sqlx::query("UPDATE leak_audits SET skipped=$2 WHERE id=$1")
                .bind(audit.id)
                .bind(skipped)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// A place whose words do not hold this value.
pub(super) fn cleaned(place: &Place, value: &str) -> Place {
    let name = without(&place.place, value);
    Place {
        file: place.file && name == place.place,
        url: place.url.clone().filter(|url| without(url, value) == *url),
        place: name,
        ..place.clone()
    }
}

/// `text` without `value`, however its letters are written, spaced or joined.
pub(super) fn without(text: &str, value: &str) -> String {
    let plain = |text: &str| -> Vec<(usize, char)> {
        text.char_indices()
            .filter(|(_, c)| c.is_alphanumeric())
            .flat_map(|(at, c)| c.to_lowercase().map(move |c| (at, c)))
            .collect()
    };
    let (have, want) = (plain(text), plain(value));
    if want.is_empty() {
        let value = value.trim();
        return if value.is_empty() {
            text.to_owned()
        } else {
            text.replace(value, REDACTED)
        };
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut from = 0;
    while from + want.len() <= have.len() {
        let here = &have[from..from + want.len()];
        if here.iter().zip(&want).all(|((_, a), (_, b))| a == b) {
            let (first, last) = (here[0].0, here[want.len() - 1].0);
            let end = last + text[last..].chars().next().map_or(0, char::len_utf8);
            ranges.push(first..end);
            from += want.len();
        } else {
            from += 1;
        }
    }
    replaced(text, &ranges)
}

fn replaced(text: &str, ranges: &[Range<usize>]) -> String {
    let mut out = String::new();
    let mut done = 0;
    for range in ranges.iter().filter(|r| !r.is_empty()) {
        if range.start >= done {
            out += &text[done..range.start];
            out += REDACTED;
        }
        done = done.max(range.end);
    }
    out + &text[done..]
}

/// `text` without any value that is known by its digest alone.
pub(super) fn recognised(text: &str, checker: &Checker, digests: &HashSet<String>) -> String {
    /// Words and signs in the longest value this finds.
    const PARTS: usize = 40;
    // A value begins and ends anywhere but inside a word.
    let (mut starts, mut ends) = (Vec::new(), Vec::new());
    let mut before = ' ';
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        if !(before.is_alphanumeric() && c.is_alphanumeric()) {
            if !c.is_whitespace() {
                starts.push(at);
            }
            if !before.is_whitespace() {
                ends.push(at);
            }
        }
        before = c;
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for start in starts {
        let after = ends.partition_point(|end| *end <= start);
        let longest = ends[after..]
            .iter()
            .take(PARTS)
            .rev()
            .find(|end| digests.contains(&checker.digest(&text[start..**end])));
        if let Some(end) = longest {
            ranges.push(start..*end);
        }
    }
    replaced(text, &ranges)
}

/// Close what belongs to a vault entry that got another value since.
pub(super) async fn close_rotated(db: &sqlx::PgPool) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE leak_findings f SET status='done',settled_by=NULL,settled_at=r.at
         FROM (SELECT x.id,min(e.at) AS at FROM leak_findings x
               JOIN vault_events e ON e.entry_id=x.entry_id AND e.action='rotate' AND e.at>x.opened_at
               WHERE x.status='open' AND x.entry_id IS NOT NULL GROUP BY x.id) r
         WHERE f.id=r.id AND f.status='open'",
    )
    .execute(db)
    .await?;
    Ok(())
}

/// One finding as a person sees it. The name of a vault entry is its
/// holder's.
#[derive(sqlx::FromRow)]
pub(super) struct Shown {
    id: Uuid,
    project_id: Uuid,
    project: String,
    repository: String,
    kind: String,
    vault: bool,
    entry: Option<String>,
    places: Json<Vec<Place>>,
    count: i32,
    why: Option<String>,
    real: Option<bool>,
    status: String,
    settled_by: Option<String>,
    rotated: bool,
    can_settle: bool,
    at: i64,
}

impl Shown {
    pub(super) fn view(&self) -> Value {
        let places: Vec<Value> = (self.places.iter())
            .map(|p| {
                json!({"place": p.place, "line": p.line, "link": p.link(&self.repository),
                    "commit": p.commit.as_deref().map(|c| &c[..c.len().min(7)])})
            })
            .collect();
        json!({"id": self.id, "project_id": self.project_id, "project_name": self.project,
            "kind": self.kind, "group": group(&self.kind), "vault": self.vault, "entry": self.entry,
            "places": places, "count": self.count, "why": self.why,
            "harmless": self.real == Some(false), "status": self.status,
            "settled_by": self.settled_by, "rotated": self.rotated,
            "can_settle": self.can_settle, "at": self.at,
            "in_commit": self.places.iter().any(|p| p.commit.is_some())})
    }
}

/// The findings `login` may see: of one audit, one by itself, or all open ones.
pub(super) async fn shown(
    db: &sqlx::PgPool,
    login: &str,
    audit: Option<Uuid>,
    one: Option<Uuid>,
) -> sqlx::Result<Vec<Shown>> {
    close_rotated(db).await?;
    sqlx::query_as(
        "SELECT f.id,f.project_id,p.name AS project,coalesce(a.repository,f.repository) AS repository,f.kind,
            f.entry_id IS NOT NULL AS vault,
            (SELECT left(v.name,80) FROM vault_entries v WHERE v.id=f.entry_id AND v.owner_login=$1) AS entry,
            f.places,cardinality(f.seen) AS count,f.why,f.real,f.status,f.settled_by,
            f.status='done' AND f.settled_by IS NULL AS rotated,m.role='admin' AS can_settle,
            floor(extract(epoch FROM f.opened_at))::bigint AS at
         FROM leak_findings f JOIN projects p ON p.id=f.project_id
         JOIN members m ON m.project_id=f.project_id AND m.login=$1
         LEFT JOIN leak_audits a ON a.id=f.audits[cardinality(f.audits)]
         WHERE leak_visible(f,$1) AND ($2::uuid IS NULL OR $2=ANY(f.audits)) AND ($3::uuid IS NULL OR f.id=$3)
           AND ($2 IS NOT NULL OR $3 IS NOT NULL OR f.status='open' AND f.real IS NOT FALSE)
         ORDER BY f.status='open' DESC,f.opened_at DESC,f.id",
    )
    .bind(login)
    .bind(audit)
    .bind(one)
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_taken_out_however_it_is_written() {
        for (text, out) in [
            ("It names Vera Example.", "It names [hidden]."),
            (
                "vera.example, VERA-EXAMPLE and VeraExample",
                "[hidden], [hidden] and [hidden]",
            ),
            ("Vera wrote it", "Vera wrote it"),
        ] {
            let out = out.replace("[hidden]", REDACTED);
            assert_eq!(without(text, "Vera Example"), out, "{text}");
        }
        assert_eq!(without("a == b", "=="), format!("a {REDACTED} b"));
        assert_eq!(without("nothing", " "), "nothing");
    }

    #[test]
    fn a_value_is_recognised_by_its_digest_alone() {
        let checker = Checker::sample(&[]);
        let digests = ["Vera Example", "+1 555 0100", "example-beta"]
            .map(|v| checker.digest(v))
            .into();
        let text = "Vera Example (+1 555 0100) at clients/example-beta/readme.md";
        assert_eq!(
            recognised(text, &checker, &digests),
            format!("{REDACTED} ({REDACTED}) at clients/{REDACTED}/readme.md")
        );
        assert_eq!(
            recognised("Vera and beta", &checker, &digests),
            "Vera and beta"
        );
    }

    #[test]
    fn a_link_points_at_the_line_or_the_commit() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let mut place = Place {
            place: "src/a b#c.rs".into(),
            line: Some(3),
            commit: Some(commit.into()),
            file: true,
            ..Place::default()
        };
        assert_eq!(
            place.link("example/app").unwrap(),
            format!("https://github.com/example/app/blob/{commit}/src/a%20b%23c.rs#L3")
        );
        place = cleaned(&place, "a B");
        assert_eq!(
            place.link("example/app").unwrap(),
            format!("https://github.com/example/app/commit/{commit}")
        );
        assert!(!place.place.contains("a b"));
    }

    #[test]
    fn every_kind_has_something_to_do() {
        for (kind, what) in [
            ("vault value", "key"),
            ("sign-in", "key"),
            ("machine name", "address"),
            ("email address", "person"),
            ("private project", "person"),
            ("wrong attribution", "attribution"),
        ] {
            assert_eq!(group(kind), what, "{kind}");
        }
    }
}
