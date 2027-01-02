use super::{Scope, Start};
use crate::{Api, App, bad};
use anyhow::Result;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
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
    /// `sc question`: `sf_question` for a shell without the tool.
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
    /// The file it names, which the client put beside the request.
    file: Option<Uuid>,
}

/// Where the replies of one turn go. Its answers outlive the turn when the
/// agent did not read them (receipt.rs).
#[derive(Clone)]
struct Replies {
    queue: std::sync::Arc<fs::File>,
    answers: crate::receipt::Answers,
    /// Which of the turn's queues this is.
    number: u32,
}

impl Replies {
    /// Anchor every access to the open directory. A renamed or replaced
    /// directory and symlinks inside the sandbox cannot redirect the host.
    fn dir(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.queue.as_raw_fd()))
    }

    fn send(&self, key: Uuid, mut reply: Value) {
        let before = self.answers.unread(&self.dir());
        if !before.is_empty() && reply.is_object() {
            reply["before"] = json!(before);
        }
        match reply_to(&self.dir(), key, &reply) {
            Ok(()) => self.answers.sent(key, self.number),
            Err(e) => eprintln!("Could not answer a command: {e:#}"),
        }
    }

    /// The answer of a command that writes: kept until it is read.
    fn answer(&self, key: Uuid, request: &Value, reply: Value) {
        if let Some((command, said)) = crate::receipt::plain(request, &reply) {
            self.answers.given(key, &command, &said);
        }
        self.send(key, reply);
    }
}

/// The turn stops reading when this is dropped.
struct Reading(Replies);

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.answers.close(&self.0.dir());
    }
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
        // Running chats know `sc question` by its former name.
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
        replies: &Replies,
        key: Uuid,
        boxes: &mut tokio::task::JoinSet<()>,
    ) -> Result<()> {
        // Gone already: the command gave up before it was read.
        let Ok(file) = take(&replies.dir(), key, "request") else {
            return Ok(());
        };
        let mut raw = Vec::new();
        file.take(LARGEST + 1).read_to_end(&mut raw)?;
        let reply = if raw.len() as u64 > LARGEST {
            json!({"error":"That is too long: 128 KiB at most."})
        } else if let Ok(marking) = serde_json::from_slice::<Marking>(&raw) {
            match self.marks {
                Some(grant) => {
                    let file = (marking.file)
                        .map(|file| take(&replies.dir(), file, "file"))
                        .transpose()?;
                    let (grant, replies) = (grant.clone(), replies.clone());
                    let answers = replies.answers.clone();
                    // Not one of `boxes`: it goes on when the turn ends.
                    answers.running(tokio::spawn(async move {
                        let words = (!grant.reads(&marking.mark)).then(|| {
                            let line = format!("sc {}", marking.mark.join(" "));
                            crate::vault::scrub::scrub_owned(line.replace(char::is_control, " "))
                        });
                        let done = grant.with(marking.mark, file).await;
                        let (name, said) = match done {
                            Ok(text) => ("text", text),
                            Err(text) => ("error", text),
                        };
                        if let Some(words) = words {
                            replies.answers.given(key, &words, &said);
                        }
                        replies.send(key, json!({ name: said }));
                    }));
                    return Ok(());
                }
                None => json!({"error":"This turn has nothing to mark."}),
            }
        } else if let Some(agent) = self.agent {
            agent.consume(raw, replies, key, boxes).await;
            return Ok(());
        } else {
            json!({"error":"This turn only marks its result with sc."})
        };
        replies.send(key, reply);
        Ok(())
    }

    pub async fn serve(&self, handle: fs::File) {
        let answers = self.marks.map(|grant| grant.answers.clone());
        let answers = answers.unwrap_or_default();
        let replies = Replies {
            queue: std::sync::Arc::new(handle),
            number: answers.queue(),
            answers,
        };
        let _reading = Reading(replies.clone());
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
            let Ok(entries) = fs::read_dir(replies.dir()) else {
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
                if let Err(e) = self.consume(&replies, key, &mut boxes).await {
                    eprintln!("Could not read a command: {e:#}");
                    replies.send(
                        key,
                        json!({"error":"The app could not read this command, so nothing was done. Give it once more."}),
                    );
                }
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
                let mut job = scope.cancel(id).await?;
                // The answer is its end. One that takes longer comes by itself.
                for _ in 0..40 {
                    if job["state"] != "running" {
                        break;
                    }
                    sleep(Duration::from_millis(250)).await;
                    job = scope.get(id, false).await?;
                }
                self.told(std::slice::from_ref(&job)).await?;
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
        // Also a job of an earlier turn of its chat. REV in a live drive sees
        // the jobs of a chat that is not its own.
        sqlx::query(
            "UPDATE background_jobs SET result_read=true
             WHERE id=ANY($1) AND NOT result_read AND (source_run=$2 OR source_run IN (
                SELECT id FROM runs WHERE conversation_id=$3 AND parent_run IS NULL AND live_drive IS NULL
                    AND NOT EXISTS(SELECT FROM runs WHERE id=$2 AND live_drive IS NOT NULL)))",
        )
        .bind(ended)
        .bind(self.source)
        .bind(self.conversation)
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
        replies: &Replies,
        key: Uuid,
        boxes: &mut tokio::task::JoinSet<()>,
    ) {
        let asked = serde_json::from_slice::<Value>(&raw).unwrap_or_default();
        let mut box_request = asked.clone();
        let name = box_request.as_object_mut().and_then(|body| {
            matches!(body.get("action").and_then(Value::as_str),
                Some("box_put" | "box_release"))
                .then(|| body.remove("box")).flatten()
        });
        if let Ok(request) = serde_json::from_value::<crate::environments::boxes::Request>(box_request) {
            let (caller, replies) = (self.caller(), replies.clone());
            boxes.spawn(async move {
                let reply = if name.as_ref().is_some_and(|name| !name.is_string()) {
                    Err(crate::bad("Supply a box name."))
                } else {
                    caller.handle_on(request, name.as_ref().and_then(Value::as_str)).await
                }
                    .unwrap_or_else(|error| json!({"error":error.1}));
                replies.answer(key, &asked, reply);
            });
            return;
        }
        let request = serde_json::from_slice::<Value>(&raw).unwrap_or_default();
        if let Ok(files) = serde_json::from_slice::<crate::test_files::Request>(&raw) {
            let caller = crate::test_files::Caller {
                app: self.app.clone(),
                conversation: self.conversation,
                project: self.project,
                login: self.login.clone(),
            };
            let replies = replies.clone();
            boxes.spawn(async move {
                let reply = caller
                    .handle(files)
                    .await
                    .unwrap_or_else(|error| json!({"error":error.1}));
                replies.answer(key, &request, reply);
            });
            return;
        }
        let reply = if let Ok(release) = serde_json::from_slice::<crate::releases::Request>(&raw) {
            crate::releases::Caller {
                app: self.app.clone(),
                run: self.source,
                conversation: self.conversation,
                project: self.project,
                login: self.login.clone(),
            }
            .handle(release)
            .await
            .unwrap_or_else(|error| json!({"error":error.1}))
        } else {
            self.dispatch(&raw)
                .await
                .unwrap_or_else(|error| json!({"error":error.1}))
        };
        replies.answer(key, &request, reply);
    }
}

/// Open what the client put into the queue and take it away there. Never a
/// link, and nothing that has another name elsewhere.
fn take(dir: &Path, key: Uuid, what: &str) -> Result<fs::File> {
    let name = dir.join(format!("{key}.{what}"));
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&name)?;
    let meta = file.metadata()?;
    fs::remove_file(&name)?;
    anyhow::ensure!(meta.is_file() && meta.nlink() == 1, "Not a regular file");
    Ok(file)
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
