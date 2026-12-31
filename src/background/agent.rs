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

/// Bytes of one request.
const LARGEST: u64 = 131_072;

#[derive(Clone)]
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

/// How the `sc` of one turn reaches the host. A turn that judges has only its
/// marks; an editing or chat turn has its jobs and machines too.
pub struct Mailbox<'a> {
    agent: Option<&'a Agent>,
    marks: Option<&'a crate::marks::Grant>,
}

/// A command that marks (marks.rs).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Marking {
    mark: Vec<String>,
}

impl<'a> Mailbox<'a> {
    pub fn of(job: &'a crate::runner::Job) -> Option<Self> {
        let marks = job.marks.as_ref().filter(|_| job.shell());
        let agent = job.background.as_ref();
        (agent.is_some() || marks.is_some()).then_some(Self { agent, marks })
    }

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

    /// Read one request. A mark is answered from its own task: what it does
    /// can take minutes, and `marks` keeps the order.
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
        file.take(LARGEST + 1).read_to_end(&mut raw)?;
        let reply = if raw.len() as u64 > LARGEST {
            json!({"error":"That is too long: 128 KiB at most."})
        } else if let Ok(marking) = serde_json::from_slice::<Marking>(&raw) {
            match self.marks {
                Some(grant) => {
                    let (grant, handle) = (grant.clone(), handle.try_clone()?);
                    boxes.spawn(async move {
                        let reply = match grant.run(marking.mark).await {
                            Ok(text) => json!({ "text": text }),
                            Err(text) => json!({ "error": text }),
                        };
                        let dir = PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
                        let _ = reply_to(&dir, key, &reply);
                    });
                    return Ok(());
                }
                None => json!({"error":"This turn has nothing to mark."}),
            }
        } else if let Some(agent) = self.agent {
            return agent.consume(raw, dir, handle, key, boxes).await;
        } else {
            json!({"error":"This turn only marks its result with sc."})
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
            if let Some(agent) = self.agent
                && beat.elapsed() >= Duration::from_secs(15)
            {
                beat = tokio::time::Instant::now();
                crate::environments::boxes::heartbeat(&agent.app, agent.source).await;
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

impl Agent {
    async fn dispatch(&self, raw: &[u8]) -> Api<Value> {
        let scope = Scope {
            app: &self.app,
            login: &self.login,
            conversation: Some(self.conversation),
        };
        match serde_json::from_slice::<Request>(raw).map_err(|_| bad("Invalid job request."))? {
            Request::Start(start) => scope.start(self.project, Some(self.source), start).await,
            Request::List => {
                let jobs = scope.rows(Some(self.project), None, false).await?;
                self.told(&jobs).await?;
                Ok(json!({ "jobs": jobs }))
            }
            Request::Status { id } => {
                let job = scope.get(id, false).await?;
                self.told(std::slice::from_ref(&job)).await?;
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
                self.told(std::slice::from_ref(&job)).await?;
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

    /// The agent has the end of these jobs from here: the app does not bring
    /// them again.
    async fn told(&self, jobs: &[Value]) -> Api<()> {
        let ended: Vec<_> = jobs
            .iter()
            .filter(|job| !matches!(job["state"].as_str(), Some("queued" | "running")))
            .filter_map(|job| job["id"].as_i64())
            .collect();
        sqlx::query(
            "UPDATE background_jobs SET result_read=true
             WHERE id=ANY($1) AND source_run=$2 AND NOT result_read",
        )
        .bind(ended)
        .bind(self.source)
        .execute(&self.app.db)
        .await?;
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

    /// One request. Test box requests can run for minutes and test files can
    /// be large, so both are answered from their own task; job requests stay
    /// in order here.
    async fn consume(
        &self,
        raw: Vec<u8>,
        dir: &Path,
        handle: &fs::File,
        key: Uuid,
        boxes: &mut tokio::task::JoinSet<()>,
    ) -> Result<()> {
        if let Ok(request) = serde_json::from_slice::<crate::environments::boxes::Request>(&raw) {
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
        if let Ok(request) = serde_json::from_slice::<crate::test_files::Request>(&raw) {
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
        let reply = if let Ok(request) = serde_json::from_slice::<crate::releases::Request>(&raw) {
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
        } else {
            self.dispatch(&raw)
                .await
                .unwrap_or_else(|error| json!({"error":error.1}))
        };
        reply_to(dir, key, &reply)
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
