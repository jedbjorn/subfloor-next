use super::{Scope, Start};
use crate::{Api, App, bad};
use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{process::Command, time::sleep};
use uuid::Uuid;

pub struct Agent {
    pub app: App,
    pub source: Uuid,
    pub conversation: Uuid,
    pub project: Uuid,
    pub login: String,
    pub questions: Option<crate::questions::Grant>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Request {
    Start(Start),
    List,
    Status {
        id: i64,
    },
    Tail {
        id: i64,
    },
    Kill {
        id: i64,
    },
    /// What uses this computer's memory, or a port.
    Programs {
        port: Option<u16>,
    },
    /// `sf-question`: the tool for whatever runs in the shell.
    Question {
        args: Value,
    },
}

impl Agent {
    /// This mailbox exists only in the turn's sandbox temp directory. The
    /// host resolves the project and chat itself. No bearer token, shared
    /// socket, model credential or network access is needed for sc.
    pub fn install(&self, cmd: &mut Command, temp: &Path, runtime: &Path) -> Result<fs::File> {
        let dir = runtime.join(".subfloor-jobs");
        fs::create_dir(&dir)?;
        let queue = temp.join(".subfloor-jobs");
        fs::create_dir(&queue)?;
        std::os::unix::fs::symlink(&queue, dir.join("queue"))?;
        let mut client = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o700)
            .open(dir.join("sc"))?;
        client.write_all(include_bytes!("../../scripts/sc"))?;
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o700)
            .open(dir.join("sf-question"))?
            .write_all(b"#!/bin/sh\nexec \"$(dirname \"$0\")/sc\" question \"$@\"\n")?;
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(dir.join("sc_media.py"))?
            .write_all(include_bytes!("../../scripts/sc_media.py"))?;
        let path = cmd
            .as_std()
            .get_envs()
            .find(|(k, _)| *k == "PATH")
            .and_then(|(_, v)| v)
            .unwrap_or_else(|| std::ffi::OsStr::new("/usr/bin:/bin"));
        cmd.env(
            "PATH",
            env::join_paths(std::iter::once(dir.clone()).chain(env::split_paths(path)))?,
        );
        Ok(fs::File::open(&queue)?)
    }

    async fn dispatch(&self, raw: &[u8]) -> Api<Value> {
        let scope = Scope {
            app: &self.app,
            login: &self.login,
            conversation: Some(self.conversation),
        };
        match serde_json::from_slice::<Request>(raw).map_err(|_| bad("Invalid job request."))? {
            Request::Start(start) => scope.start(self.project, Some(self.source), start).await,
            Request::List => Ok(json!({"jobs":scope.rows(Some(self.project),None,false).await?})),
            Request::Status { id } => {
                let job = scope.get(id, false).await?;
                self.told(&job).await?;
                Ok(job)
            }
            Request::Tail { id } => {
                let mut job = scope.get(id, true).await?;
                // The log so far, for an agent that wants more than its end.
                let trees = self.app.cfg.state.join("worktrees");
                let tree = trees.join(self.conversation.to_string());
                let aside = crate::outputs::aside(self.conversation).filter(|_| !tree.exists());
                let files = crate::full::Files {
                    aside: aside.is_some(),
                    ..crate::full::Files::of(&self.app, &self.login, self.conversation, self.source)
                };
                let name = super::worker::name(id);
                files.place(&name, aside.as_deref().unwrap_or(&tree)).await;
                if let Some(log) = job["log"].as_str() {
                    job["log"] = files.located(&name, log).into();
                }
                self.told(&job).await?;
                Ok(job)
            }
            Request::Kill { id } => {
                let job = scope.cancel(id).await?;
                // It stopped the job itself: that is no news later.
                sqlx::query(
                    "UPDATE background_jobs SET result_read=true WHERE id=$1 AND source_run=$2",
                )
                .bind(id)
                .bind(self.source)
                .execute(&self.app.db)
                .await?;
                Ok(job)
            }
            Request::Programs { port } => Ok(crate::programs::list(port).await),
            Request::Question { args } => {
                let Some(grant) = &self.questions else {
                    return Err(bad(
                        "This work decides by itself. Go on with the choice you recommend.",
                    ));
                };
                match crate::questions::run(grant, args).await {
                    Ok(text) => Ok(json!({ "text": text })),
                    Err(text) => Ok(json!({ "error": text })),
                }
            }
        }
    }

    /// Whether a job of this turn is still queued or running.
    pub(crate) async fn unfinished(&self) -> sqlx::Result<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM background_jobs
                WHERE source_run=$1 AND state IN ('queued','running'))",
        )
        .bind(self.source)
        .fetch_one(&self.app.db)
        .await
    }

    /// The agent has this job's end from here: the app does not bring it again.
    async fn told(&self, job: &Value) -> Api<()> {
        if !matches!(job["state"].as_str(), Some("queued" | "running")) {
            sqlx::query(
                "UPDATE background_jobs SET result_read=true WHERE id=$1 AND source_run=$2",
            )
            .bind(job["id"].as_i64())
            .bind(self.source)
            .execute(&self.app.db)
            .await?;
        }
        Ok(())
    }

    fn caller(&self) -> crate::environments::boxes::Caller {
        crate::environments::boxes::Caller {
            app: self.app.clone(),
            run: self.source,
            conversation: self.conversation,
            project: self.project,
            login: self.login.clone(),
        }
    }

    /// Read one request. Test box requests can run for minutes and test files
    /// can be large, so both are answered from their own task; job requests
    /// stay in order here.
    async fn consume(
        &self,
        dir: &Path,
        handle: &fs::File,
        key: Uuid,
        boxes: &mut tokio::task::JoinSet<()>,
    ) -> Result<()> {
        let name = dir.join(format!("{key}.request"));
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&name)?;
        fs::remove_file(&name)?;
        anyhow::ensure!(file.metadata()?.is_file(), "Not a regular request");
        let mut raw = Vec::new();
        file.take(131073).read_to_end(&mut raw)?;
        if raw.len() <= 131072
            && let Ok(request) = serde_json::from_slice::<crate::environments::boxes::Request>(&raw)
        {
            let caller = self.caller();
            let handle = handle.try_clone()?;
            boxes.spawn(async move {
                let reply = caller
                    .handle(request)
                    .await
                    .unwrap_or_else(|error| json!({"error":error.1}));
                let dir = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
                let _ = reply_to(&dir, key, &reply);
            });
            return Ok(());
        }
        if raw.len() <= 131072
            && let Ok(request) = serde_json::from_slice::<crate::test_files::Request>(&raw)
        {
            let caller = crate::test_files::Caller {
                app: self.app.clone(),
                conversation: self.conversation,
                project: self.project,
                login: self.login.clone(),
            };
            let handle = handle.try_clone()?;
            boxes.spawn(async move {
                let reply = caller
                    .handle(request)
                    .await
                    .unwrap_or_else(|error| json!({"error":error.1}));
                let dir = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
                let _ = reply_to(&dir, key, &reply);
            });
            return Ok(());
        }
        let release = (raw.len() <= 131072)
            .then(|| serde_json::from_slice::<crate::releases::Request>(&raw).ok())
            .flatten();
        let reply = if let Some(request) = release {
            crate::releases::Caller {
                app: self.app.clone(),
                run: self.source,
                conversation: self.conversation,
                project: self.project,
                login: self.login.clone(),
            }
            .handle(request)
            .await
            .unwrap_or_else(|error| json!({"error":error.1}))
        } else if raw.len() > 131072 {
            json!({"error":"Job request too large."})
        } else {
            self.dispatch(&raw)
                .await
                .unwrap_or_else(|error| json!({"error":error.1}))
        };
        reply_to(dir, key, &reply)
    }

    pub async fn serve(&self, handle: fs::File) {
        // Anchor every access to the open directory. A renamed or replaced
        // directory and symlinks inside the sandbox cannot redirect the host.
        let dir = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
        // Dropping this set when the turn ends stops its box requests too.
        let mut boxes = tokio::task::JoinSet::new();
        let mut beat = tokio::time::Instant::now();
        loop {
            sleep(Duration::from_millis(150)).await;
            while boxes.try_join_next().is_some() {}
            // While this turn lives, its test box lease and queue place do.
            if beat.elapsed() >= Duration::from_secs(15) {
                beat = tokio::time::Instant::now();
                crate::environments::boxes::heartbeat(&self.app, self.source).await;
            }
            let Ok(entries) = fs::read_dir(&dir) else {
                return;
            };
            for entry in entries.flatten().take(256) {
                let name = entry.file_name();
                let Some(stem) = name.to_str().and_then(|name| name.strip_suffix(".request"))
                else {
                    continue;
                };
                let Ok(key) = Uuid::parse_str(stem) else {
                    continue;
                };
                let _ = self.consume(&dir, &handle, key, &mut boxes).await;
            }
        }
    }
}

fn reply_to(dir: &Path, key: Uuid, reply: &Value) -> Result<()> {
    let tmp = dir.join(format!("{}.tmp", Uuid::new_v4()));
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?
        .write_all(&serde_json::to_vec(reply)?)?;
    fs::rename(tmp, dir.join(format!("{key}.reply")))?;
    Ok(())
}
