//! Evidence: what shows that a feature does what its spec says. Its media, the
//! files of a sprint, mini-sprint or Build on it, go seven days after its spec
//! freezes or its card closes; its numbers are benchmarks and stay. When the
//! seven days run is the database's business (0138_evidence.sql); here a person
//! looks at the files, and the server owner moves them to their folder before
//! they go.
use crate::{
    Api, App,
    api::access,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    io::{ErrorKind, Write},
    path::{Path as FsPath, PathBuf},
};
use uuid::Uuid;

/// Where moved files go, in the home folder of the server's account.
const FOLDER: &str = "Subfloor evidence";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/projects/{id}/features/{feature}/evidence", get(show))
        .route(
            "/api/projects/{id}/features/{feature}/evidence/move",
            post(move_all),
        )
}

/// Every few seconds, beside the expiry of files: seven days that are over
/// take a feature's earlier benchmark runs with them.
pub(crate) async fn expire(app: &App) {
    if let Err(e) = sqlx::query("SELECT evidence_sweep()")
        .execute(&app.db)
        .await
    {
        eprintln!("Could not end a feature's evidence: {e}");
    }
}

/// The reader's own files of one feature, and when they go.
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
        .fetch_one(&app.db)
        .await?;
    // Only the server owner puts files on the server's disk, once they have a date.
    if login == LOCAL && !view["deletes_at"].is_null() {
        let (name, card) = names(&app.db, project, feature).await?;
        view["folder"] = json!(format!("~/{FOLDER}/{name}/{card}"));
    }
    Ok(Json(view))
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
            ceil(extract(epoch FROM min(o.expires_at)))::bigint AS until,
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

/// The next time a file outside the warning window can enter it.
pub(crate) async fn next_warning(db: &PgPool, login: &str) -> sqlx::Result<Option<i64>> {
    sqlx::query_scalar(
        "SELECT ceil(extract(epoch FROM min(o.expires_at)-interval '3 days'))::bigint
         FROM outputs o JOIN runs r ON r.id=o.run_id
         JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE o.kept_at IS NULL AND o.bytes IS NOT NULL AND o.evidence AND c.owner_login=$1
            AND r.feature_id IS NOT NULL AND o.expires_at>now()+interval '3 days'
            AND o.expires_at<'infinity'",
    )
    .bind(login)
    .fetch_one(db)
    .await
}

/// A name that is one plain part of a path, a hundred bytes at most.
fn part(text: &str) -> String {
    short(&plain(text), 100)
}

/// A file's name: a long one loses the end of its stem and keeps its extension.
fn file_part(text: &str) -> String {
    let clean = plain(text);
    match clean.rsplit_once('.') {
        Some((stem, end)) if !stem.is_empty() && end.len() <= 20 => {
            format!("{}.{end}", short(stem, 99 - end.len()))
        }
        _ => short(&clean, 100),
    }
}

fn short(text: &str, limit: usize) -> String {
    let text = text[..text.floor_char_boundary(limit)].trim_end();
    if text.is_empty() {
        "unnamed".into()
    } else {
        text.to_owned()
    }
}

fn plain(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    clean.trim().trim_matches('.').trim().to_owned()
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

/// Move all the owner's files of a feature that have a deletion date to their
/// folder on the server. Each is written and verified before the stored copy is
/// released. Work that has not ended, running or waiting to go on, still reads
/// its own.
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
        "SELECT o.id,o.name,r.status IN ('queued','running') OR r.status='blocked'
            AND (r.resume_at IS NOT NULL OR r.reserve_held
                OR coalesce(r.delivery->>'stage','') IN ('limited','escalated'))
         FROM outputs o
         JOIN runs r ON r.id=o.run_id JOIN conversations c ON c.id=r.conversation_id
         WHERE r.feature_id=$2 AND c.project_id=$1 AND c.owner_login=$3 AND o.evidence
            AND o.bytes IS NOT NULL AND o.expires_at>statement_timestamp()
            AND o.expires_at<'infinity'
         ORDER BY r.created_at,o.name,o.id",
    )
    .bind(project)
    .bind(feature)
    .bind(&login)
    .fetch_all(&app.db)
    .await?;
    if files.is_empty() {
        return Err(conflict(
            "No file here has a deletion date to move it from.",
        ));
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
    for (id, name, open) in files {
        let mut not = |error: &str| failed.push(json!({"id":id,"name":name,"error":error}));
        if open {
            not("Its work has not ended.");
            continue;
        }
        let mut tx = app.db.begin().await?;
        // Held until the copy is written, so it is not deleted meanwhile.
        let Some(bytes) = sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT bytes FROM outputs WHERE id=$1 AND bytes IS NOT NULL
                AND expires_at>statement_timestamp() AND expires_at<'infinity' FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        else {
            not("It is no longer here.");
            continue;
        };
        let (into, file) = (folder.clone(), file_part(&name));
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
    app.private_changed_in(
        &login,
        crate::changes::What::about(crate::changes::About::Attention),
    );
    Ok(Json(
        json!({"moved":moved,"failed":failed,"folder":shown(&folder)}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_part_of_a_path_and_a_taken_one_gets_a_number() {
        assert_eq!(part("12 Totals/net: \u{7}all"), "12 Totals-net- -all");
        assert_eq!(part(".."), "unnamed");
        assert_eq!(part(" .hidden. "), "hidden");
        assert!(part(&"é".repeat(200)).len() <= 100);
        let long = file_part(&format!("{}.webm", "é".repeat(200)));
        assert!(long.len() <= 100 && long.ends_with("é.webm"), "{long}");
        assert_eq!(file_part("proof.png"), "proof.png");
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
