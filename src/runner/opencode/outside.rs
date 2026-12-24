//! Approve for me on OpenCode, outside the checkout. Claude Code and Codex
//! put a stopped write to the person themselves; OpenCode 2.6.3 cannot tell a
//! write outside its folder from a read, so here the mounts are the limit
//! and it asks with a tool of the daemon's: a folder and why. The person
//! answers in Check in like for any stopped command (`approval`), and the host
//! opens that one folder in the running sandbox (`confine::allow`). It stays
//! open until the turn ends; the credential mask stays over it.
use crate::{
    commands::Mode,
    held,
    research::{mcp, tool::Reply},
    runner::{Job, approval, confine, process::Interactive},
};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::oneshot, time::Instant};

pub(super) const TOOL: &str = "write_outside";
const DESCRIPTION: &str = "Here you can write only in the checkout and your temporary folder; everything else is read-only. When the task needs a change elsewhere on this computer, ask for that folder. The person allows or denies it, and once allowed your shell and edits can write there until this turn ends. Ask for the narrowest folder that exists.";
/// How long one call waits: shorter than any harness gives a tool.
const WAIT: Duration = Duration::from_secs(240);

const ALLOWED: &str = "Allowed. You can write in this folder until this turn ends.";
const REFUSED: &str =
    "Not allowed. Finish what you can without it, do not work around it, and say what is left.";
const LATER: &str = "The person has not answered yet. Go on with other work, or ask for the same folder again to keep waiting.";
const BUSY: &str = "The person is still answering another request. Ask again after it.";

/// Whether this turn's mounts hold it to its checkout and it may ask.
pub(super) fn offered(job: &Job) -> bool {
    job.commands == Mode::Approve && !job.investigates() && !job.closing && approval::offered(job)
}

pub(super) fn listing() -> Value {
    json!({"name":TOOL,"description":DESCRIPTION,"inputSchema":{
        "type":"object","additionalProperties":false,"required":["folder","why"],
        "properties":{
            "folder":{"type":"string","description":"Absolute path of an existing folder."},
            "why":{"type":"string","description":"One short plain phrase for the person."}}}})
}

/// One call as it came from OpenCode.
pub(super) struct Call {
    pub id: Value,
    pub arguments: Value,
    pub answer: oneshot::Sender<Value>,
}

impl Call {
    fn say(self, ok: bool, text: &str) {
        let reply = Reply {
            ok,
            text: text.to_owned(),
            images: Vec::new(),
        };
        let _ = self.answer.send(mcp::reply_result(self.id, &reply));
    }
}

/// The folder asked for, with no links left in it, or why it cannot be.
fn folder(asked: &str, cwd: &Path, hidden: &confine::Hidden) -> Result<PathBuf, &'static str> {
    let path = Path::new(asked);
    if !path.is_absolute() {
        return Err("Give the folder's absolute path.");
    }
    let missing = "There is no such folder. Ask for the one it would be in.";
    let real = path.canonicalize().map_err(|_| missing)?;
    // A folder or, in a chat's worktree, a file.
    if real.starts_with(cwd.join(".git")) {
        return Err("Git data stays read-only in this mode. The host commits your work.");
    }
    if !real.is_dir() {
        return Err(missing);
    }
    if real.parent().is_none() {
        return Err("Ask for a folder, not the whole computer.");
    }
    if real.starts_with(cwd) {
        return Err("This is in your checkout: you can write there already.");
    }
    if hidden.covers(&real) {
        return Err("This folder holds sign-ins or keys and stays hidden.");
    }
    Ok(real)
}

struct Waiting<'a> {
    folder: PathBuf,
    reply: held::Pending<'a>,
    /// The call to answer, and when to tell it to ask on.
    call: Option<(Call, Instant)>,
}

/// The folders of one turn.
pub(super) struct Folders<'a> {
    cwd: &'a Path,
    /// The chat's own private folder, as the mask knows it.
    chat: Option<&'a Path>,
    open: Vec<PathBuf>,
    refused: Vec<PathBuf>,
    waiting: Option<Waiting<'a>>,
}

impl<'a> Folders<'a> {
    pub(super) fn new(cwd: &'a Path, chat: Option<&'a Path>) -> Self {
        Self {
            cwd,
            chat,
            open: Vec::new(),
            refused: Vec::new(),
            waiting: None,
        }
    }

    pub(super) fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// `busy`: another request of this turn waits for the person.
    pub(super) async fn ask(
        &mut self,
        cli: &Interactive,
        job: &'a Job,
        sid: &str,
        call: Call,
        busy: bool,
    ) -> Result<()> {
        let hidden = confine::hidden(self.chat);
        let asked = call.arguments["folder"].as_str().unwrap_or_default();
        let folder = match folder(asked, self.cwd, &hidden) {
            Ok(folder) => folder,
            Err(why) => {
                call.say(false, why);
                return Ok(());
            }
        };
        if self.open.iter().any(|open| folder.starts_with(open)) {
            call.say(true, ALLOWED);
            return Ok(());
        }
        if self.refused.contains(&folder) {
            call.say(false, REFUSED);
            return Ok(());
        }
        let until = Instant::now() + WAIT;
        if let Some(waiting) = &mut self.waiting {
            if waiting.folder == folder {
                waiting.call = Some((call, until));
            } else {
                call.say(false, BUSY);
            }
            return Ok(());
        }
        if busy {
            call.say(false, BUSY);
            return Ok(());
        }
        let what = format!("write in {}", folder.display());
        if crate::commands::allowed_later(job, &approval::wants("OpenCode", &what)).await? {
            self.grant(cli, folder, Some(call));
            return Ok(());
        }
        let why = call.arguments["why"].as_str().map(str::to_owned);
        let key = format!("outside:{}", uuid::Uuid::new_v4());
        match approval::ask(job, sid, &key, "OpenCode", &what, why.as_deref()).await? {
            Some(reply) => {
                self.waiting = Some(Waiting {
                    folder,
                    reply,
                    call: Some((call, until)),
                });
            }
            None => call.say(false, REFUSED),
        }
        Ok(())
    }

    /// The person's answer, or None when the open call has waited long
    /// enough. Cancel safe.
    pub(super) async fn next(&mut self) -> Result<Option<held::Reply>> {
        let Some(waiting) = &mut self.waiting else {
            return std::future::pending().await;
        };
        let until = waiting.call.as_ref().map(|(_, until)| *until);
        tokio::select! {
            biased;
            reply = waiting.reply.as_mut() => reply.map(Some),
            () = tokio::time::sleep_until(until.unwrap_or_else(Instant::now)), if until.is_some() => Ok(None),
        }
    }

    pub(super) async fn settle(
        &mut self,
        cli: &Interactive,
        job: &Job,
        reply: Option<held::Reply>,
    ) -> Result<()> {
        let Some(reply) = reply else {
            if let Some((call, _)) = self.waiting.as_mut().and_then(|w| w.call.take()) {
                call.say(false, LATER);
            }
            return Ok(());
        };
        let Some(waiting) = self.waiting.take() else {
            return Ok(());
        };
        let call = waiting.call.map(|(call, _)| call);
        if approval::allowed(&reply) {
            self.grant(cli, waiting.folder, call);
        } else {
            self.refused.push(waiting.folder);
            if let Some(call) = call {
                call.say(false, REFUSED);
            }
        }
        reply.sent(job).await
    }

    fn grant(&mut self, cli: &Interactive, folder: PathBuf, call: Option<Call>) {
        let opened = cli.id().is_some_and(|pid| {
            confine::allow(pid, &folder)
                .inspect_err(|e| eprintln!("Could not open a folder in a running sandbox: {e}"))
                .is_ok()
        });
        if opened {
            self.open.push(folder);
        }
        if let Some(call) = call {
            if opened {
                call.say(true, ALLOWED);
            } else {
                call.say(false, "The host could not open this folder. It needs Full access: say so in your answer.");
            }
        }
    }

    /// The prompt ended: no answer is awaited any more.
    pub(super) async fn withdraw(&mut self, job: &Job) -> Result<()> {
        if self.waiting.take().is_some() {
            held::withdraw(job).await?;
        }
        Ok(())
    }
}

#[test]
fn only_a_real_folder_outside_the_checkout_can_be_asked_for() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    for dir in ["checkout/.git", "checkout/src", "other", "keys/deep"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::os::unix::fs::symlink(root.join("keys"), root.join("innocent")).unwrap();
    std::os::unix::fs::symlink(root.join("other"), root.join("link")).unwrap();
    let hidden = confine::Hidden::of(vec![root.join("keys")]);
    let ask = |path: &str| {
        let path = root.join(path);
        folder(path.to_str().unwrap(), &root.join("checkout"), &hidden)
    };
    // The person is asked about the real place, not the link.
    assert_eq!(ask("link").unwrap(), root.join("other"));
    for refused in [
        "checkout/src",
        "checkout/.git",
        "keys/deep",
        "innocent",
        "absent",
    ] {
        assert!(ask(refused).is_err(), "{refused}");
    }
    for refused in ["/", "other", ""] {
        assert!(folder(refused, &root.join("checkout"), &hidden).is_err());
    }
}
