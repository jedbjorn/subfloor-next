//! Evidence: what shows that a feature does what its spec says. Measurements
//! stay for good as short Markdown. Media, the files of a sprint, mini-sprint
//! or Build on a feature, go seven days after its spec freezes or its card
//! closes. When the seven days run is the database's business
//! (0138_evidence.sql); here a person reads both, the server owner moves the
//! files to their folder before they go, and measurements are added.
use crate::{
    Api, App,
    api::access,
    auth::{LOCAL, Operator},
    bad, conflict, denied, planning, teammates,
    vault::{detect, scrub},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Extension, Path, Query, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use std::{
    io::{ErrorKind, Write},
    path::{Path as FsPath, PathBuf},
};
use uuid::Uuid;

/// The most entries one request adds.
const ENTRIES: usize = 500;
/// Where moved files go, in the home folder of the server's account.
const FOLDER: &str = "Subfloor evidence";
const SECRET: &str = "A vault value appears in this text. Keep secrets out of project records.";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/features/{feature}/evidence", get(show))
        .route(
            "/api/projects/{id}/features/{feature}/evidence/move",
            post(move_all),
        )
        .route(
            "/api/projects/{id}/measurements",
            get(search).post(add).layer(DefaultBodyLimit::max(4 << 20)),
        )
}

/// One feature's measurements, and the reader's own files of it.
async fn show(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path((project, feature)): Path<(Uuid, Uuid)>,
) -> Api {
    access(&app, project, &login, false).await?;
    let mut view = sqlx::query_scalar::<_, Value>(include_str!("evidence.sql"))
        .bind(project)
        .bind(feature)
        .bind(&login)
        .bind(teammates::owner(&app))
        .fetch_one(&app.db)
        .await?;
    // Only the server owner puts files on the server's disk.
    if login == LOCAL {
        let (name, card) = names(&app.db, project, feature).await?;
        view["folder"] = json!(format!("~/{FOLDER}/{name}/{card}"));
    }
    Ok(Json(view))
}

#[derive(Deserialize)]
struct Search {
    q: String,
}

/// The features whose measurements hold these words, for the person's search.
async fn search(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Query(Search { q }): Query<Search>,
) -> Api {
    access(&app, project, &login, false).await?;
    let features = sqlx::query_scalar::<_, Uuid>(
        "SELECT DISTINCT feature_id FROM measurements WHERE project_id=$1 AND $2<>''
         AND strpos(lower(concat_ws(' ',title,body,commit_id,machine,repeat_how,source,measured_on::text)),lower($2))>0",
    )
    .bind(project)
    .bind(q.trim())
    .fetch_all(&app.db)
    .await?;
    Ok(Json(json!({ "features": features })))
}

/// One measurement as a file or an agent sends it.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Entry {
    /// The feature's number.
    pub feature: Option<i32>,
    /// Its spec's number, if it is about one.
    pub spec: Option<i32>,
    pub title: Option<String>,
    pub body: Option<String>,
    pub commit: Option<String>,
    pub machine: Option<String>,
    pub repeat: Option<String>,
    /// The day it was measured, YYYY-MM-DD.
    pub measured: Option<String>,
    /// Where an imported one comes from.
    pub source: Option<String>,
}

impl Entry {
    fn texts(&self) -> impl Iterator<Item = &str> {
        [
            &self.title,
            &self.body,
            &self.commit,
            &self.machine,
            &self.repeat,
            &self.source,
        ]
        .into_iter()
        .flatten()
        .map(String::as_str)
    }
}

pub(crate) struct Added {
    pub feature: Uuid,
    pub number: i32,
    pub title: String,
    /// Already on record: nothing was added.
    pub there: bool,
}

pub(crate) enum Refused {
    Entry(String),
    Db(sqlx::Error),
}

impl From<sqlx::Error> for Refused {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

/// Short text of at most `limit` bytes, or nothing.
fn kept<'a>(
    value: &'a Option<String>,
    name: &str,
    limit: usize,
) -> Result<Option<&'a str>, Refused> {
    let Some(text) = value.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if text.contains('\0') {
        return Err(Refused::Entry(format!("The {name} is not plain text.")));
    }
    if text.len() > limit {
        return Err(Refused::Entry(format!(
            "The {name} is {} bytes; the most is {limit}. Keep key numbers only.",
            text.len()
        )));
    }
    Ok(Some(text))
}

/// YYYY-MM-DD, a day the calendar has.
fn day(text: &str) -> bool {
    let b = text.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || ![0, 1, 2, 3, 5, 6, 8, 9]
            .iter()
            .all(|i| b[*i].is_ascii_digit())
    {
        return false;
    }
    let number = |from: usize, to: usize| text[from..to].parse::<u32>().unwrap_or(0);
    let (year, month, day) = (number(0, 4), number(5, 7), number(8, 10));
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 28 + u32::from(leap),
        _ => 0,
    };
    year >= 2000 && (1..=days).contains(&day)
}

/// Add one measurement under the project's edit lock (`planning::editing`).
/// The same one a second time adds nothing. It touches no file and no
/// countdown.
pub(crate) async fn record(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    entry: &Entry,
    by: &str,
    via: &str,
) -> Result<Added, Refused> {
    let no = |text: &str| Refused::Entry(text.to_owned());
    if entry.texts().any(scrub::contains_secret) {
        // Noted as a finding too, like any other record.
        for text in entry.texts() {
            let scope = detect::Scope {
                project: Some(project),
                chat: None,
                run: None,
            };
            detect::seen(
                detect::At::new("project records", detect::Direction::Model).scope(scope),
                text,
            );
        }
        return Err(no(SECRET));
    }
    let title = kept(&entry.title, "title", 240)?.ok_or_else(|| no("Send a title."))?;
    let body = kept(&entry.body, "body", 4096)?.ok_or_else(|| no("Send the numbers in body."))?;
    let commit = kept(&entry.commit, "commit", 100)?;
    let machine = kept(&entry.machine, "machine", 160)?;
    let repeat = kept(&entry.repeat, "way to repeat it", 1024)?;
    let source = kept(&entry.source, "source", 400)?;
    let measured = kept(&entry.measured, "date measured", 10)?;
    if measured.is_some_and(|d| !day(d)) {
        return Err(no("Send the date measured as YYYY-MM-DD."));
    }
    let number = entry
        .feature
        .ok_or_else(|| no("Send the feature's number."))?;
    let feature = sqlx::query_scalar::<_, Uuid>(
        "SELECT feature_id FROM feature_numbers WHERE project_id=$1 AND number=$2",
    )
    .bind(project)
    .bind(number)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| Refused::Entry(format!("No feature {number} in this project.")))?;
    let spec = match entry.spec {
        Some(n) => Some(
            sqlx::query_scalar::<_, Uuid>(
                "SELECT d.id FROM documents d JOIN document_numbers n ON n.document_id=d.id
                 WHERE d.project_id=$1 AND n.number=$2 AND d.kind='spec'
                    AND (d.feature_id=$3 OR d.feature_id IS NULL)",
            )
            .bind(project)
            .bind(n)
            .bind(feature)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| Refused::Entry(format!("Feature {number} has no spec {n}.")))?,
        ),
        None => None,
    };
    let (date, future) = sqlx::query_as::<_, (String, bool)>(
        "SELECT d::text,d>(now() AT TIME ZONE 'UTC')::date+1
         FROM (SELECT coalesce($1::date,(now() AT TIME ZONE 'UTC')::date) AS d) day",
    )
    .bind(measured)
    .fetch_one(&mut **tx)
    .await?;
    if future {
        return Err(no("The date measured is in the future."));
    }
    let same = sqlx::query_scalar::<_, i32>(
        "SELECT number FROM measurements WHERE feature_id=$1 AND title=$2 AND body=$3
            AND measured_on=$4::date AND commit_id IS NOT DISTINCT FROM $5
            AND machine IS NOT DISTINCT FROM $6 AND repeat_how IS NOT DISTINCT FROM $7
            AND spec_id IS NOT DISTINCT FROM $8 LIMIT 1",
    )
    .bind(feature)
    .bind(title)
    .bind(body)
    .bind(&date)
    .bind(commit)
    .bind(machine)
    .bind(repeat)
    .bind(spec)
    .fetch_optional(&mut **tx)
    .await?;
    let added = |number, there| Added {
        feature,
        number,
        title: title.to_owned(),
        there,
    };
    if let Some(number) = same {
        return Ok(added(number, true));
    }
    let new = sqlx::query_scalar::<_, i32>(
        "INSERT INTO measurements(project_id,feature_id,spec_id,number,title,body,commit_id,machine,
            repeat_how,source,measured_on,added_by,added_via)
         SELECT $1,$2,$3,coalesce(max(number),0)+1,$4,$5,$6,$7,$8,$9,$10::date,$11,$12
         FROM measurements WHERE project_id=$1
         RETURNING number",
    )
    .bind(project)
    .bind(feature)
    .bind(spec)
    .bind(title)
    .bind(body)
    .bind(commit)
    .bind(machine)
    .bind(repeat)
    .bind(source)
    .bind(&date)
    .bind(by)
    .bind(via)
    .fetch_one(&mut **tx)
    .await?;
    Ok(added(new, false))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    /// Each read on its own: a wrong one is refused and the others go in.
    measurements: Vec<Value>,
}

/// A project admin adds measurements to existing features, also shipped or
/// retired ones. Every entry says what became of it.
async fn add(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Json(batch): Json<Batch>,
) -> Api {
    access(&app, project, &login, true).await?;
    if batch.measurements.is_empty() || batch.measurements.len() > ENTRIES {
        return Err(bad("Send 1 to 500 measurements at a time."));
    }
    let mut tx = planning::editing(&app, project, &login).await?;
    let (mut results, mut new) = (Vec::new(), 0);
    for (at, value) in batch.measurements.into_iter().enumerate() {
        let refused = |reason: String| json!({"entry":at+1,"status":"refused","reason":reason});
        let entry = match serde_json::from_value::<Entry>(value) {
            Ok(entry) => entry,
            Err(e) => {
                results.push(refused(format!("Not a measurement: {e}.")));
                continue;
            }
        };
        // An imported number says when it was measured.
        if entry
            .measured
            .as_deref()
            .is_none_or(|d| d.trim().is_empty())
        {
            results.push(refused("Send the date measured as YYYY-MM-DD.".into()));
            continue;
        }
        results.push(
            match record(&mut tx, project, &entry, &login, "import").await {
                Ok(added) => {
                    new += usize::from(!added.there);
                    let status = if added.there { "there" } else { "added" };
                    json!({"entry":at+1,"status":status,"number":added.number})
                }
                Err(Refused::Entry(reason)) => refused(reason),
                Err(Refused::Db(e)) => return Err(e.into()),
            },
        );
    }
    // Nothing new leaves the project as it was.
    if new > 0 {
        tx.commit().await?;
        app.changed();
    } else {
        tx.rollback().await?;
    }
    Ok(Json(json!({ "results": results })))
}

/// The files of one feature whose deletion is three days away or less, for
/// the person whose files they are.
#[derive(sqlx::FromRow, serde::Serialize, Debug, PartialEq)]
pub(crate) struct Due {
    #[serde(skip)]
    pub project: Uuid,
    pub feature: Uuid,
    pub number: i32,
    pub title: String,
    /// Unix seconds: when the first of them goes.
    #[serde(skip)]
    pub until: i64,
    pub files: i64,
    pub bytes: i64,
}

pub(crate) async fn due(db: &PgPool, login: &str) -> sqlx::Result<Vec<Due>> {
    sqlx::query_as(
        "SELECT c.project_id AS project,f.id AS feature,n.number,f.title,
            floor(extract(epoch FROM min(o.expires_at)))::bigint AS until,
            count(*) AS files,sum(octet_length(o.bytes))::bigint AS bytes
         FROM outputs o JOIN runs r ON r.id=o.run_id
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         JOIN features f ON f.id=r.feature_id JOIN feature_numbers n ON n.feature_id=f.id
         WHERE o.kept_at IS NULL AND o.bytes IS NOT NULL AND o.evidence AND c.owner_login=$1
            AND o.expires_at>now() AND o.expires_at<'infinity'
         GROUP BY c.project_id,f.id,n.number,f.title
         HAVING min(o.expires_at)<=now()+interval '3 days'
         ORDER BY min(o.expires_at),n.number",
    )
    .bind(login)
    .fetch_all(db)
    .await
}

/// A name that is one plain part of a path.
fn part(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let clean = clean.trim().trim_matches('.').trim();
    let clean = clean[..clean.floor_char_boundary(100)].trim_end();
    if clean.is_empty() {
        "unnamed".into()
    } else {
        clean.to_owned()
    }
}

/// The folder names of a project and one of its features.
async fn names(db: &PgPool, project: Uuid, feature: Uuid) -> Api<(String, String)> {
    let (name, number, title) = sqlx::query_as::<_, (String, i32, String)>(
        "SELECT p.name,n.number,f.title FROM projects p
         JOIN features f ON f.project_id=p.id JOIN feature_numbers n ON n.feature_id=f.id
         WHERE p.id=$1 AND f.id=$2",
    )
    .bind(project)
    .bind(feature)
    .fetch_one(db)
    .await?;
    Ok((part(&name), part(&format!("{number} {title}"))))
}

/// `proof.png`, then `proof-2.png` and on.
fn numbered(name: &str, n: u32) -> String {
    if n == 1 {
        return name.to_owned();
    }
    match name.rsplit_once('.') {
        Some((stem, end)) if !stem.is_empty() => format!("{stem}-{n}.{end}"),
        _ => format!("{name}-{n}"),
    }
}

/// Write a new file and read it back. Nothing there is ever overwritten.
fn write_new(folder: &FsPath, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    for n in 1..10_000 {
        let path = folder.join(numbered(name, n));
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let written = file
            .write_all(bytes)
            .and_then(|()| file.sync_all())
            .and_then(|()| std::fs::read(&path))
            .and_then(|back| {
                (back == bytes)
                    .then_some(())
                    .ok_or_else(|| std::io::Error::other("The copy does not match."))
            })
            .and_then(|()| std::fs::File::open(folder)?.sync_all());
        if let Err(e) = written {
            // Ours, made just now.
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        return Ok(path);
    }
    Err(std::io::Error::other("Too many files have this name."))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveAll {}

/// Move all the owner's files of a feature to their folder on the server.
/// Each is written and verified before the stored copy is released.
async fn move_all(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path((project, feature)): Path<(Uuid, Uuid)>,
    Json(MoveAll {}): Json<MoveAll>,
) -> Api {
    access(&app, project, &login, false).await?;
    if login != LOCAL {
        return Err(denied());
    }
    let files = sqlx::query_as::<_, (Uuid, String, bool)>(
        "SELECT o.id,o.name,r.status IN ('queued','running') FROM outputs o
         JOIN runs r ON r.id=o.run_id JOIN conversations c ON c.id=r.conversation_id
         WHERE r.feature_id=$2 AND c.project_id=$1 AND c.owner_login=$3 AND o.evidence
            AND o.bytes IS NOT NULL AND o.expires_at>statement_timestamp()
         ORDER BY r.created_at,o.name,o.id",
    )
    .bind(project)
    .bind(feature)
    .bind(&login)
    .fetch_all(&app.db)
    .await?;
    if files.is_empty() {
        return Err(conflict("There is no file left here to move."));
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .ok_or_else(|| bad("The server's account has no home folder."))?;
    let (name, card) = names(&app.db, project, feature).await?;
    let folder = home.join(FOLDER).join(name).join(card);
    let shown = |path: &FsPath| {
        path.strip_prefix(&home).map_or_else(
            |_| path.display().to_string(),
            |rest| format!("~/{}", rest.display()),
        )
    };
    let (mut moved, mut failed) = (Vec::new(), Vec::new());
    for (id, name, running) in files {
        let mut not = |error: &str| failed.push(json!({"id":id,"name":name,"error":error}));
        // A running sprint still reads its own proof.
        if running {
            not("Its work still runs.");
            continue;
        }
        let mut tx = app.db.begin().await?;
        // Held until the copy is written, so it is not deleted meanwhile.
        let Some(bytes) = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT bytes FROM outputs WHERE id=$1 AND bytes IS NOT NULL
                AND expires_at>statement_timestamp() FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        else {
            not("It is no longer here.");
            continue;
        };
        let (into, file) = (folder.clone(), part(&name));
        let written = tokio::task::spawn_blocking(move || write_new(&into, &file, &bytes))
            .await
            .map_err(std::io::Error::other)
            .and_then(|r| r);
        let path = match written {
            Ok(path) => path,
            Err(e) => {
                eprintln!("Could not move an evidence file: {e}");
                not("Could not write the copy. The file stays here.");
                continue;
            }
        };
        sqlx::query(
            "UPDATE outputs SET bytes=NULL,moved_to=$2,expires_at=statement_timestamp() WHERE id=$1",
        )
        .bind(id)
        .bind(shown(&path))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        moved.push(json!({"id":id,"name":name,"path":shown(&path)}));
    }
    app.private_changed(&login);
    Ok(Json(
        json!({"moved":moved,"failed":failed,"folder":shown(&folder)}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_is_one_the_calendar_has() {
        for good in ["2026-12-25", "2028-02-29", "2000-02-29", "2027-01-31"] {
            assert!(day(good), "{good}");
        }
        for bad in [
            "2027-02-29",
            "2100-02-29",
            "2026-13-01",
            "2026-04-31",
            "2026-1-1",
            "26-12-25",
            "2026-12-25 ",
            "today",
            "",
        ] {
            assert!(!day(bad), "{bad}");
        }
    }

    #[test]
    fn a_name_is_one_part_of_a_path_and_a_taken_one_gets_a_number() {
        assert_eq!(part("12 Totals/net: \u{7}all"), "12 Totals-net- -all");
        assert_eq!(part(".."), "unnamed");
        assert_eq!(part(" .hidden. "), "hidden");
        assert!(part(&"é".repeat(200)).len() <= 100);
        assert_eq!(numbered("proof.png", 1), "proof.png");
        assert_eq!(numbered("proof.png", 3), "proof-3.png");
        assert_eq!(numbered("proof", 2), "proof-2");
    }

    #[test]
    fn a_copy_never_overwrites() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Subfloor evidence/one/two");
        let first = write_new(&dir, "proof.png", b"one").unwrap();
        let second = write_new(&dir, "proof.png", b"two").unwrap();
        // A link in the way is not followed or replaced.
        std::os::unix::fs::symlink("/nowhere", dir.join("proof-3.png")).unwrap();
        let third = write_new(&dir, "proof.png", b"three").unwrap();
        assert_eq!(std::fs::read(first).unwrap(), b"one");
        assert_eq!(std::fs::read(second).unwrap(), b"two");
        assert_eq!(third.file_name().unwrap(), "proof-4.png");
    }
}
