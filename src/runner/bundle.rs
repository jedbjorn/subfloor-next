//! Export one recorded approval without opening the operator's Git repository.
use super::process;
use crate::{
    Api, App,
    attribution::{self, Credits},
    auth::Operator,
    bad, conflict, denied, missing,
};
use axum::{
    extract::{Extension, Path, RawQuery, State},
    http::{HeaderMap, Method, header},
    response::{IntoResponse, Response},
};
use std::{path::Path as FsPath, time::Duration};
use tokio::{sync::Semaphore, time::timeout};
use uuid::Uuid;

static EXPORTS: Semaphore = Semaphore::const_new(2);

/// How much one export may hold: what the computer has free for it.
pub(crate) fn budget() -> usize {
    crate::scheduler::memory::room().max(64 << 20)
}

/// How long Git may take with a change of this size before it counts as hung.
pub(crate) fn patience(diff: &str) -> Duration {
    Duration::from_secs(180 + 8 * (diff.len() as u64 >> 20))
}

#[derive(sqlx::FromRow, PartialEq)]
struct Approved {
    path: String,
    base: String,
    tree: String,
    diff: String,
    completed: i64,
}

async fn approved(app: &App, login: &str, id: Uuid) -> Api<Approved> {
    Ok(sqlx::query_as(
        "SELECT p.path,r.delivery#>>'{rounds,-1,base}' AS base,
                r.delivery#>>'{rounds,-1,tree}' AS tree,r.diff,
                floor(extract(epoch FROM r.finished_at))::bigint AS completed
         FROM runs r JOIN conversations c ON r.conversation_id=c.id
         JOIN projects p ON p.id=c.project_id
         JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND git_handoff(r,p.id,true)",
    )
    .bind(id)
    .bind(login)
    .fetch_one(&app.db)
    .await?)
}

pub(crate) async fn download(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    RawQuery(query): RawQuery,
    method: Method,
    headers: HeaderMap,
) -> Api<Response> {
    if query.is_some() {
        return Err(bad("Only the final approved change can be downloaded."));
    }
    if method != Method::GET
        || headers.contains_key("sec-purpose")
        || headers
            .get("sec-fetch-site")
            .is_some_and(|s| s != "same-origin" && s != "none")
    {
        return Err(denied());
    }
    let access = app.permissions.subscribe();
    let candidate = approved(&app, &login, id).await?;
    let _slot = EXPORTS
        .try_acquire()
        .map_err(|_| conflict("Git export is busy. Try again shortly."))?;
    let credits = attribution::of(&app.db, id).await?.ok_or_else(missing)?;
    let bundle = timeout(patience(&candidate.diff), export(&candidate, &credits))
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or_else(|| {
            conflict(
                "Could not rebuild the approved tree. Check that the original base is in the project's own .git/objects and the computer has memory free. The patch remains available.",
            )
        })?;

    // Membership and the approved record must still hold after packing.
    if approved(&app, &login, id).await? != candidate || access.has_changed().unwrap_or(true) {
        return Err(missing());
    }
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"subfloor-{id}.bundle\""),
            ),
        ],
        bundle,
    )
        .into_response())
}

async fn export(candidate: &Approved, credits: &Credits) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        matches!(candidate.base.len(), 40 | 64)
            && candidate.base.len() == candidate.tree.len()
            && candidate
                .base
                .bytes()
                .chain(candidate.tree.bytes())
                .all(|b| b.is_ascii_hexdigit())
    );
    let limit = budget();
    let mut cmd = object_command(FsPath::new(&candidate.path)).await?;
    cmd.args([include_str!("bundle.sh"), "bundle"])
        .arg(&candidate.base)
        .arg(&candidate.tree)
        .arg(candidate.completed.to_string())
        .arg(limit.to_string())
        .arg(format!("Reviewed changes\n\n{}", credits.sign("")))
        .args(<[&str; 2]>::from(attribution::split(&credits.author())))
        .args([attribution::NAME, attribution::EMAIL]);
    let (status, out, _) = process::execute(&mut cmd, candidate.diff.as_bytes(), |pipe| {
        process::capture(pipe, limit)
    })
    .await?;
    anyhow::ensure!(status.success() && !out.truncated);
    Ok(out.bytes)
}

/// The size of the scratch space of one Git process: the objects of a change,
/// its pack and the lists beside them.
pub(crate) fn workspace() -> String {
    ((128 << 20) + 2 * budget()).to_string()
}

// Object reads for both export and integration use the same isolated Git
// process. The caller supplies only a fixed script and validated IDs.
pub(super) async fn object_command(path: &FsPath) -> anyhow::Result<tokio::process::Command> {
    inspection(path, false).await
}

pub(super) async fn source_command(path: &FsPath) -> anyhow::Result<tokio::process::Command> {
    inspection(path, true).await
}

async fn inspection(path: &FsPath, check_clean: bool) -> anyhow::Result<tokio::process::Command> {
    let objects = path.join(".git/objects");
    let info = objects.join("info");
    anyhow::ensure!(tokio::fs::canonicalize(&info).await? == info);
    let mut cmd = process::command(FsPath::new("/usr/bin/bwrap"), FsPath::new("/"));
    process::push_limits(&mut cmd);
    cmd.args([
        "--unshare-all",
        "--unshare-user",
        "--disable-userns",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--clearenv",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
    ]);
    for path in [
        "/bin",
        "/lib",
        "/lib64",
        "/usr/bin",
        "/usr/lib",
        "/usr/lib64",
    ] {
        cmd.args(["--ro-bind-try", path, path]);
    }
    // Only the clean-base check needs the working files and index. Keep
    // both read-only and hide the project's own Git administration files.
    if check_clean {
        let index = path.join(".git/index");
        anyhow::ensure!(tokio::fs::symlink_metadata(&index).await?.is_file());
        cmd.arg("--ro-bind")
            .arg(path)
            .args([
                "/checkout",
                "--tmpfs",
                "/checkout/.git",
                "--remount-ro",
                "/checkout/.git",
                "--ro-bind",
            ])
            .arg(index)
            .arg("/index");
    }
    // Git builds that use /dev/urandom for temporary filenames (including
    // Ubuntu's Git 2.43) need this device when applying a patch to the index.
    cmd.args(["--dev-bind", "/dev/urandom", "/dev/urandom"]);
    // Mask nested alternates. The kernel reclaims the bounded tmpfs even
    // when the daemon dies or the client disconnects mid-export.
    cmd.args(["--dev-bind", "/dev/null", "/dev/null", "--ro-bind"])
        .arg(&objects)
        .args([
            "/objects",
            "--tmpfs",
            "/objects/info",
            "--remount-ro",
            "/objects/info",
            "--size",
            &workspace(),
            "--tmpfs",
            "/work",
            "--chdir",
            "/work",
            "--remount-ro",
            "/",
            "--",
            "/bin/sh",
            "-eu",
            "-c",
        ]);
    Ok(cmd)
}
