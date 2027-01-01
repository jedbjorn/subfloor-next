//! The host's only way onto a test box: Tailscale SSH as the box account,
//! to a device picked from the live tagged list. No keys, no typed address
//! and none of the person's SSH settings: Tailscale vouches for the host
//! keys. Agents reach this through the lease owner only.
use super::{
    client::{self, Fault},
    process::{self, ProcessGroup},
};
use crate::attribution::{EMAIL, NAME};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

pub mod hypervisor;
mod ubuntu;
mod update;
pub use ubuntu::{quiescence_supported, quiescent, rolling_diff};
pub use update::Update;

const SCRIPT: &str = include_str!("boxes/fingerprint.sh");
pub const STAGING: &str = include_str!("boxes/staging.sh");
const TIDY: &str = concat!(
    include_str!("boxes/staging.sh"),
    include_str!("boxes/tidy.sh")
);

/// Per-loan scratch lives with, but never inside, the read-only Test files.
pub const SCRATCH: &str = concat!(
    include_str!("boxes/staging.sh"),
    include_str!("boxes/scratch.sh")
);
/// Relative outputs belong to this loan. An explicit ~/work or $HOME still
/// names the real checkout or account, including its preinstalled tools.
pub const ROLLING_CWD: &str = "cd \"$sf_work/output\" || exit 1\n";
pub const TEST_TAG: &str = "tag:sf-test";

/// The host binds a configured address to a live Tailscale node ID.
/// No command may run while an upgraded record is still unbound.
#[derive(Clone, Debug, sqlx::FromRow)]
pub struct Target {
    pub peer_id: Option<String>,
    pub address: String,
    pub account: String,
}

/// The live tailnet view. The same program `tagged_devices` reads.
pub async fn status() -> Result<Value> {
    let mut cmd = client::tailscale();
    cmd.args(["status", "--json"]);
    let text = timeout(
        Duration::from_secs(5),
        process::output(&mut cmd, 4 * 1024 * 1024),
    )
    .await
    .context("tailscale status timed out")??;
    Ok(serde_json::from_str(&text)?)
}

/// Whether the tailnet still offers this device as a test box. One fixed
/// sentence for each refusal.
#[cfg(test)]
pub fn device(overview: &Value, address: &str) -> Result<(), &'static str> {
    if !tagged(overview, address)? {
        return Err(OFFLINE);
    }
    Ok(())
}

/// The same checks without requiring the device to be online, for a VM that
/// is powered off between runs. Ok(online) when the device qualifies.
pub fn tagged(overview: &Value, address: &str) -> Result<bool, &'static str> {
    Ok(peer(overview, address)?["Online"] == true)
}

pub const OFFLINE: &str = "The test box is offline.";
pub(crate) const STATUS_FAILED: &str = "Check Tailscale on the server.";
pub(crate) const NOT_CONNECTED: &str = "Connect the server to Tailscale first.";
pub(crate) const PRODUCTION: &str = "Production devices cannot be test boxes.";
pub(crate) const MISSING_TAG: &str = "The device must carry tag:sf-test.";
pub(crate) const MISSING: &str = "The test box is not on the tailnet.";
pub(crate) const AMBIGUOUS: &str = "Several devices match this test box.";
pub(crate) const WRONG_ID: &str = "The test box identity could not be verified.";

fn names(device: &Value, wanted: &str) -> bool {
    let dns = device["DNSName"]
        .as_str()
        .unwrap_or("")
        .trim_end_matches('.');
    let host = device["HostName"].as_str().unwrap_or("");
    !wanted.is_empty()
        && (dns.eq_ignore_ascii_case(wanted)
            || host.eq_ignore_ascii_case(wanted)
            || dns
                .split('.')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case(wanted))
            || device["TailscaleIPs"]
                .as_array()
                .is_some_and(|ips| ips.iter().any(|ip| ip == wanted)))
}

/// Resolve among *all* live peers before checking the tag: an untagged
/// namesake is ambiguous too. Never use a peer-map key as the node ID.
fn peer<'a>(overview: &'a Value, address: &str) -> Result<&'a Value, &'static str> {
    if overview["BackendState"] != "Running" {
        return Err(NOT_CONNECTED);
    }
    let wanted = address.trim_end_matches('.');
    let peers = overview["Peer"].as_object().ok_or(MISSING)?;
    let mut matching = peers.values().filter(|p| names(p, wanted));
    let found = matching.next().ok_or(MISSING)?;
    if matching.next().is_some() {
        return Err(AMBIGUOUS);
    }
    if super::dev::production(found) {
        return Err(PRODUCTION);
    }
    if !found["Tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().all(Value::is_string) && tags.iter().any(|t| t == TEST_TAG))
    {
        return Err(MISSING_TAG);
    }
    let server = &overview["Self"];
    let valid_id = |v: &Value| v["ID"].as_str().is_some_and(|s| !s.is_empty());
    if !valid_id(server)
        || !valid_id(found)
        || server["ID"] == found["ID"]
        || names(server, wanted)
        || peers.values().filter(|p| p["ID"] == found["ID"]).count() != 1
    {
        return Err(WRONG_ID);
    }
    Ok(found)
}

pub fn identity<'a>(overview: &'a Value, address: &str) -> Result<&'a str, &'static str> {
    peer(overview, address)?["ID"].as_str().ok_or(WRONG_ID)
}

/// Always dispatch to the canonical route from this observation, even
/// when the record was created with a short name or an address alias.
pub fn route(device: &Value) -> Option<&str> {
    let dns = device["DNSName"]
        .as_str()
        .unwrap_or("")
        .trim_end_matches('.');
    let ips = device["TailscaleIPs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    std::iter::once(dns)
        .chain(ips)
        .chain(device["HostName"].as_str())
        .find(|s| super::dev::tailnet_address(s))
}

/// A peer can be renamed in Tailscale. Follow its stable ID only when
/// the old name is gone, never when it is ambiguous or has been reused.
pub fn binding<'a>(
    overview: &'a Value,
    address: &str,
    known: Option<&str>,
) -> Result<&'a Value, &'static str> {
    let found = match (peer(overview, address), known) {
        (Err(MISSING), Some(id)) => overview["Peer"]
            .as_object()
            .and_then(|peers| peers.values().find(|p| p["ID"] == id))
            .ok_or(MISSING)?,
        (result, _) => result?,
    };
    let id = found["ID"].as_str().ok_or(WRONG_ID)?;
    if known.is_some_and(|expected| id != expected)
        || identity(overview, route(found).ok_or(WRONG_ID)?)? != id
    {
        return Err(WRONG_ID);
    }
    Ok(found)
}

fn bound<'a>(overview: &'a Value, target: &Target) -> Result<&'a Value, &'static str> {
    let id = target.peer_id.as_deref().ok_or(WRONG_ID)?;
    binding(overview, &target.address, Some(id))
}

pub fn authorize(overview: &Value, target: &Target) -> Result<bool, &'static str> {
    Ok(bound(overview, target)?["Online"] == true)
}

/// Quote one argument for the box's POSIX login shell.
pub fn quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', r"'\''"))
}

/// The exact command the agent asked for, one quoted word per argument, in
/// a subshell so `exit` or `exec` cannot hide the host's completion marker.
pub fn agent_command(argv: &[String]) -> String {
    let words: Vec<_> = argv.iter().map(|a| quote(a)).collect();
    format!("( {} )", words.join(" "))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The host saw the command finish with this status.
    Exited(i32),
    /// The connection never came about: the command did not run.
    NotStarted(Fault),
    /// The connection ended before the host saw the command finish.
    Uncertain,
    /// The host stopped waiting. A command from `exec` may still be running.
    TimedOut,
}

#[derive(Debug)]
pub struct Ran {
    pub outcome: Outcome,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

impl Ran {
    fn refused(fault: Fault) -> Self {
        Self {
            outcome: Outcome::NotStarted(fault),
            stdout: String::new(),
            stderr: String::new(),
            truncated: false,
        }
    }

    /// Why this is no answer from the box.
    pub fn fault(&self) -> Fault {
        match self.outcome {
            Outcome::NotStarted(fault) => fault,
            _ => Fault::NoAnswer,
        }
    }
}

struct Captured {
    head: Vec<u8>,
    tail: Vec<u8>,
    truncated: bool,
}

// Keep the first `limit` bytes and the last 512, draining everything so a
// full pipe never stalls the box command. The marker is always at the end.
async fn capture(mut reader: impl AsyncRead + Unpin, limit: usize) -> std::io::Result<Captured> {
    let mut out = Captured {
        head: Vec::new(),
        tail: Vec::new(),
        truncated: false,
    };
    let mut buf = vec![0; 8192];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Ok(out);
        }
        let keep = n.min(limit - out.head.len());
        out.head.extend_from_slice(&buf[..keep]);
        out.truncated |= keep < n;
        out.tail.extend_from_slice(&buf[..n]);
        if out.tail.len() > 512 {
            out.tail.drain(..out.tail.len() - 512);
        }
    }
}

fn marker() -> String {
    format!("SFEXIT-{}", uuid::Uuid::new_v4().simple())
}

/// What the host's two marker lines say, and the error output without them.
struct Finished {
    /// The box began the command.
    started: bool,
    code: Option<i32>,
    text: String,
}

fn finish(stderr: Captured, mark: &str) -> Finished {
    let tail = String::from_utf8_lossy(&stderr.tail);
    let code = tail.lines().rev().find_map(|line| {
        line.strip_prefix(mark)
            .and_then(|rest| rest.trim().parse::<i32>().ok())
    });
    let mut text = String::from_utf8_lossy(&stderr.head).into_owned();
    // Whatever a login script prints first is not the command's.
    let start = format!("{mark} start\n");
    let begun = text.find(&start);
    if let Some(at) = begun {
        text.drain(..at + start.len());
    }
    if let Some(at) = text.rfind(&format!("\n{mark} ")) {
        text.truncate(at);
    } else if text.starts_with(&format!("{mark} ")) {
        text.clear();
    }
    Finished {
        started: begun.is_some() || code.is_some(),
        code,
        text,
    }
}

/// Run one host-built command line on the box as its account. Nothing from
/// the host environment reaches the child: the process starts cleared.
pub async fn exec(
    target: &Target,
    remote: &str,
    input: Vec<u8>,
    limit: usize,
    wait: Duration,
) -> Result<Ran> {
    run_on(target, remote, Input::Bytes(input), limit, wait).await
}

/// Run an agent's command. What it started ends with it, also when the wait
/// runs out or the connection drops.
pub async fn run(target: &Target, command: &str, limit: usize, wait: Duration) -> Result<Ran> {
    run_on(
        target,
        &super::remote::tied(command),
        Input::Open,
        limit,
        wait,
    )
    .await
}

/// The same as `exec`, with files streamed on its input, each after its line.
pub async fn exec_files(
    target: &Target,
    remote: &str,
    files: &[(String, std::path::PathBuf, u64)],
    limit: usize,
    wait: Duration,
) -> Result<Ran> {
    run_on(target, remote, Input::Files(files.to_vec()), limit, wait).await
}

/// The same as `exec`, with a file from the server's cache streamed on its input.
pub async fn exec_file(
    target: &Target,
    remote: &str,
    file: &Path,
    size: u64,
    limit: usize,
    wait: Duration,
) -> Result<Ran> {
    let source = tokio::fs::File::open(file).await?;
    ensure!(
        source.metadata().await?.len() == size,
        "the file changed size"
    );
    run_on(target, remote, Input::File(source, size), limit, wait).await
}

enum Input {
    Bytes(Vec<u8>),
    /// Nothing, and not closed before the command has ended.
    Open,
    File(tokio::fs::File, u64),
    /// Several files, each after its own first line.
    Files(Vec<(String, std::path::PathBuf, u64)>),
}

/// The Tailscale SSH client for one box, still without a remote command.
/// `tailscale ssh` hands what follows the name to OpenSSH. That finds the
/// account's own `~/.ssh` whatever HOME says, so it is told to leave the
/// settings and keys there alone: Tailscale's sign-in needs neither.
pub async fn connect(target: &Target) -> Result<tokio::process::Command, Fault> {
    if !valid_account(&target.account) {
        return Err(Fault::Refused);
    }
    // Neither an old grant nor pending cleanup authorizes a new dispatch.
    let overview = status().await.map_err(|_| Fault::Client)?;
    let chosen = bound(&overview, target).map_err(|_| Fault::Refused)?;
    if chosen["Online"] != true {
        return Err(Fault::NoAnswer);
    }
    let address = route(chosen).ok_or(Fault::Refused)?;
    let mut cmd = client::tailscale();
    cmd.arg("ssh")
        .arg(format!("{}@{}", target.account, address))
        .args(["-F", "none", "-T", "-oBatchMode=yes", "-oIdentityFile=none"])
        .args(super::dev::ALIVE);
    Ok(cmd)
}

async fn run_on(
    target: &Target,
    remote: &str,
    input: Input,
    limit: usize,
    wait: Duration,
) -> Result<Ran> {
    let mark = marker();
    // Debian packages keep the server tools in a versioned directory.
    // Check and run with the same PATH without changing the guest profile.
    const POSTGRES: &str = r#"if ! command -v initdb >/dev/null 2>&1; then
        for sf_pg in /usr/lib/postgresql/*/bin; do
            if [ -x "$sf_pg/initdb" ]; then PATH="$sf_pg:$PATH"; fi
        done
        unset sf_pg
        export PATH
    fi"#;
    let line = format!(
        "echo {mark} start >&2; {POSTGRES}; {remote}; printf '\\n%s %s\\n' {mark} \"$?\" >&2"
    );
    let mut cmd = match connect(target).await {
        Ok(cmd) => cmd,
        Err(fault) => return Ok(Ran::refused(fault)),
    };
    cmd.arg(line)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            Fault::Client.log(&e.to_string());
            return Ok(Ran::refused(Fault::Client));
        }
    };
    let _group = ProcessGroup(child.id().context("missing child PID")? as i32);
    let mut stdin = child.stdin.take().context("no stdin")?;
    let stdout = child.stdout.take().context("no stdout")?;
    let stderr = child.stderr.take().context("no stderr")?;
    let send = async move {
        match input {
            Input::Open => return Ok(Some(stdin)),
            Input::Bytes(bytes) => {
                let _ = stdin.write_all(&bytes).await;
            }
            Input::File(file, size) => {
                let mut body = tokio::io::AsyncReadExt::take(file, size);
                let _ = tokio::io::copy(&mut body, &mut stdin).await;
            }
            Input::Files(files) => {
                // One open at a time: a first send can be thousands of files.
                for (line, file, size) in files {
                    let Ok(file) = tokio::fs::File::open(file).await else {
                        break;
                    };
                    if stdin.write_all(line.as_bytes()).await.is_err() {
                        break;
                    }
                    let mut body = tokio::io::AsyncReadExt::take(file, size);
                    if tokio::io::copy(&mut body, &mut stdin).await.is_err() {
                        break;
                    }
                }
            }
        }
        drop(stdin);
        Ok::<_, std::io::Error>(None)
    };
    let work = async {
        let (_, out, err, status) = tokio::try_join!(
            send,
            capture(stdout, limit),
            capture(stderr, limit),
            child.wait()
        )?;
        Ok::<_, std::io::Error>((out, err, status))
    };
    let Ok(result) = timeout(wait, work).await else {
        return Ok(Ran {
            outcome: Outcome::TimedOut,
            stdout: String::new(),
            stderr: String::new(),
            truncated: false,
        });
    };
    let (out, err, status) = result?;
    let truncated = out.truncated || err.truncated;
    let ended = finish(err, &mark);
    let mut stderr = ended.text;
    let outcome = match ended.code {
        Some(code) => Outcome::Exited(code),
        None if ended.started => Outcome::Uncertain,
        None => {
            let fault = Fault::read(status, out.head.is_empty(), &stderr);
            fault.log(&stderr);
            stderr.clear();
            match fault {
                // A line that went dead can have lost the box's first word.
                Fault::NoAnswer => Outcome::Uncertain,
                fault => Outcome::NotStarted(fault),
            }
        }
    };
    Ok(Ran {
        outcome,
        stdout: String::from_utf8_lossy(&out.head).into_owned(),
        stderr,
        truncated,
    })
}

pub fn valid_account(account: &str) -> bool {
    let b = account.as_bytes();
    (1..=32).contains(&b.len())
        && (b[0].is_ascii_lowercase() || b[0] == b'_')
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-".contains(c))
}

/// A project's name on a box: from its ID, never from user text.
fn short(project: uuid::Uuid) -> String {
    project.simple().to_string()[..12].to_owned()
}

/// The host-owned directory a `put` writes to.
pub fn work_dir(project: uuid::Uuid) -> String {
    format!("\"$HOME/work/{}\"", short(project))
}

/// Where the checkout waits for the project's next loan.
const KEPT: &str = ".cache/subfloor/kept";
/// A checkout that takes more kilobytes than this starts over at a send, and
/// does not wait for a next loan.
const MOST: u64 = 15 << 20;

/// The run's checkout as a git bundle: the commit at HEAD with its history,
/// plus one commit on top holding uncommitted changes when there are any.
pub struct Bundle {
    /// Deleted when this is dropped.
    pub file: tempfile::NamedTempFile,
    /// The one ref inside the bundle: `refs/subfloor/box-put/<id>`.
    pub reference: String,
    /// The commit the box checks out.
    pub commit: String,
    pub uncommitted: bool,
}

fn object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|c| c.is_ascii_hexdigit())
}

pub(crate) async fn git_line(worktree: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = super::git::git(worktree);
    cmd.args(args);
    let text = process::output(&mut cmd, 16 * 1024).await?;
    let line = text.trim().to_owned();
    ensure!(object_id(&line), "unexpected git output");
    Ok(line)
}

/// Written to a file in `scratch`, whatever its size.
pub async fn bundle(worktree: &Path, scratch: &Path) -> Result<Bundle> {
    let file = tempfile::NamedTempFile::new_in(scratch)?;
    let tree = super::job_tree(worktree, true).await?;
    let head = git_line(worktree, &["rev-parse", "--verify", "HEAD^{commit}"]).await?;
    let committed = git_line(worktree, &["rev-parse", "--verify", "HEAD^{tree}"]).await?;
    let uncommitted = tree != committed;
    let commit = if uncommitted {
        let mut cmd = super::git::git(worktree);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        cmd.env("GIT_AUTHOR_NAME", NAME)
            .env("GIT_COMMITTER_NAME", NAME)
            .env("GIT_AUTHOR_EMAIL", EMAIL)
            .env("GIT_COMMITTER_EMAIL", EMAIL)
            .env("GIT_AUTHOR_DATE", format!("@{now} +0000"))
            .env("GIT_COMMITTER_DATE", format!("@{now} +0000"))
            .args(["commit-tree", &tree, "-p", &head, "--no-gpg-sign", "-m"])
            .arg("Uncommitted changes from the run");
        let text = process::output(&mut cmd, 16 * 1024).await?;
        let commit = text.trim().to_owned();
        ensure!(object_id(&commit), "unexpected git output");
        commit
    } else {
        head
    };
    Ok(Bundle {
        uncommitted,
        ..packed(worktree, commit, file).await?
    })
}

/// One commit with its history, for a release's tests.
pub async fn pack(repo: &Path, commit: &str, scratch: &Path) -> Result<Bundle> {
    ensure!(object_id(commit), "not a commit");
    let file = tempfile::NamedTempFile::new_in(scratch)?;
    packed(repo, commit.to_owned(), file).await
}

async fn packed(worktree: &Path, commit: String, file: tempfile::NamedTempFile) -> Result<Bundle> {
    // A bundle carries refs, so name the commit under a private ref just
    // long enough to pack it. The ref is removed whatever happens.
    let reference = format!("refs/subfloor/box-put/{}", uuid::Uuid::new_v4().simple());
    let mut create = super::git::git(worktree);
    create.args(["update-ref", &reference, &commit]);
    process::output(&mut create, 16 * 1024).await?;
    let mut pack = super::git::git(worktree);
    pack.args(["bundle", "create", "--quiet"])
        .arg(file.path())
        .arg(&reference);
    let packed = process::output(&mut pack, 16 * 1024).await;
    let mut remove = super::git::git(worktree);
    remove.args(["update-ref", "-d", &reference]);
    let removed = process::output(&mut remove, 16 * 1024).await;
    packed.context("Cannot bundle the worktree")?;
    removed?;
    Ok(Bundle {
        file,
        reference,
        commit,
        uncommitted: false,
    })
}

/// What a `put` left on the box.
pub struct Put {
    pub outcome: Outcome,
    pub commit: String,
    pub uncommitted: bool,
}

/// The box-side unpack: a git checkout of the bundle's one ref in the work
/// dir, exactly its files beside the compiled code of an earlier one. It
/// prints the checked-out commit. No remote is configured.
fn unpack(dir: &str, kept: &str, reference: &str) -> String {
    format!(
        "( set -e; {SCRATCH}dir={dir} kept={kept} reference='{reference}' most={MOST}\n{})",
        include_str!("boxes/unpack.sh")
    )
}

/// Ship the run's checkout as a git bundle into the work dir. The box gets
/// real history and the exact commit under test, and never a credential.
pub async fn put(
    target: &Target,
    worktree: &Path,
    scratch: &Path,
    project: uuid::Uuid,
) -> Result<Put> {
    send(target, &bundle(worktree, scratch).await?, project).await
}

/// Unpack a bundle in the project's work dir on the box.
pub async fn send(target: &Target, bundle: &Bundle, project: uuid::Uuid) -> Result<Put> {
    let size = std::fs::metadata(bundle.file.path())?.len();
    let dir = work_dir(project);
    let kept = format!("\"$HOME/{KEPT}/{}\"", short(project));
    // Ten minutes, and a second for every further megabyte: a slow line may
    // take its time, a dead one is noticed.
    let ran = exec_file(
        target,
        &unpack(&dir, &kept, &bundle.reference),
        bundle.file.path(),
        size,
        16 * 1024,
        Duration::from_secs(600 + (size >> 20)),
    )
    .await?;
    let outcome = match ran.outcome {
        Outcome::Exited(0) if ran.stdout.trim() != bundle.commit => Outcome::Exited(1),
        other => other,
    };
    Ok(Put {
        outcome,
        commit: bundle.commit.clone(),
        uncommitted: bundle.uncommitted,
    })
}

/// Before grant, after use and before any capture. No project needed to
/// clear private guest inputs; never depend on a list of known copies.
/// `project`: whose checkout to take away. `keep`: whose compiled code may
/// wait for its next loan; every other project's goes, and so does this one
/// when it is too large or leaves less than `room` bytes free.
pub async fn tidy(
    target: &Target,
    aliases: &[uuid::Uuid],
    project: Option<uuid::Uuid>,
    keep: Option<uuid::Uuid>,
    room: u64,
) -> Result<Outcome> {
    let machine = aliases
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let name = |id: Option<uuid::Uuid>| id.map(short).unwrap_or_default();
    let command = format!(
        "sh -s -- remove '{}' {machine} '{}' {MOST} {}",
        name(project),
        name(keep),
        room / 1024
    );
    staging(target, &command).await
}

/// After a release: remove the project's compiled code and what a loan left
/// in its scratch. Nobody holds the box. Returns the bytes that went.
pub async fn clear(target: &Target, project: uuid::Uuid) -> Result<u64> {
    let command = format!(
        "( set -e; {STAGING}cd \"$HOME\"; sum=0\n\
         for old in {KEPT}/{} .cache/subfloor/scratch; do\n\
         sf_dir \"$old\"; [ -d \"$old\" ] || continue\n\
         sum=$((sum + $(du -sk \"$old\" | cut -f1)))\n\
         find \"$old\" -type d -exec chmod u+rwx {{}} +; rm -rf -- \"$old\"\n\
         done; echo \"$sum\" )",
        short(project)
    );
    let wait = Duration::from_secs(300);
    let ran = exec(target, &command, Vec::new(), 4096, wait).await?;
    ensure!(
        ran.outcome == Outcome::Exited(0),
        "the box did not confirm it"
    );
    Ok(ran.stdout.trim().parse::<u64>()? * 1024)
}

/// Check the image as it booted, without cleaning away evidence.
pub async fn no_staging(target: &Target) -> Result<Outcome> {
    staging(target, "sh -s -- inspect").await
}

async fn staging(target: &Target, command: &str) -> Result<Outcome> {
    let ran = exec(
        target,
        command,
        TIDY.as_bytes().to_vec(),
        4096,
        Duration::from_secs(120),
    )
    .await?;
    Ok(match ran.outcome {
        Outcome::Exited(0) if ran.truncated || ran.stdout.lines().last() != Some("clean") => {
            Outcome::Uncertain
        }
        other => other,
    })
}

/// What the host can see of a box: category → observations.
pub type Fingerprint = BTreeMap<String, BTreeSet<String>>;

pub fn parse(text: &str) -> Option<Fingerprint> {
    let mut fingerprint = Fingerprint::new();
    let mut done = false;
    for line in text.lines() {
        let Some((category, item)) = line.split_once('\t') else {
            continue;
        };
        if category == "done" {
            done = true;
            continue;
        }
        if category.len() > 16 || item.len() > 2048 {
            if matches!(category, "path" | "cred" | "ubuntu-proof") {
                return None;
            }
            continue;
        }
        fingerprint
            .entry(category.to_owned())
            .or_default()
            .insert(item.to_owned());
    }
    done.then_some(fingerprint)
}

/// Fingerprint the box. Bounded in size and time; a missing end line means
/// the outcome is unknown and the caller must not treat the box as clean.
pub async fn fingerprint(target: &Target) -> Result<Fingerprint, Fault> {
    let ran = exec(
        target,
        "sh -s",
        SCRIPT.as_bytes().to_vec(),
        8 * 1024 * 1024,
        Duration::from_secs(180),
    )
    .await
    .map_err(|_| Fault::NoAnswer)?;
    if ran.outcome != Outcome::Exited(0) || ran.truncated {
        return Err(ran.fault());
    }
    parse(&ran.stdout).ok_or(Fault::NoAnswer)
}

/// Outside every watched root (including /var/lib and /var/local).
pub const RETURN_FOLDER: &str = "subfloor-returns";

/// Only indices into the original request are accepted as move receipts. With
/// `discard`, what does not fit aside from /tmp is deleted, and not in them.
pub async fn move_paths(
    target: &Target,
    loan: uuid::Uuid,
    paths: &[String],
    room: u64,
    discard: bool,
) -> (Vec<String>, bool) {
    let script = quote(include_str!("boxes/move.py"));
    let cmd = format!(
        r#"sudo -n /usr/bin/python3 -IS -c {script} "$SF_BOX_ROOT" {RETURN_FOLDER} {loan} {room} {discard}"#
    );
    let input = serde_json::to_vec(paths).unwrap();
    let Ok(ran) = exec(target, &cmd, input, 1024 * 1024, Duration::from_secs(180)).await else {
        return (vec![], false);
    };
    let moved = ran
        .stdout
        .lines()
        .filter_map(|line| paths.get(line.parse::<usize>().ok()?).cloned())
        .collect();
    let done = ran.outcome == Outcome::Exited(0)
        && !ran.truncated
        && ran.stdout.lines().last() == Some("done");
    (moved, done)
}

/// Only remove newly observed immutable IDs, on the engine that owns them.
/// Older pictures have no IDs: never remove a container by name alone.
pub async fn stop_work(
    target: &Target,
    before: &Fingerprint,
    after: &Fingerprint,
    grace: u64,
) -> bool {
    let mut command = format!(
        r#"(set -e
if [ -n "$SF_BOX_ROOT" ]; then
    "$SF_BOX_ROOT/fakebin/stop-work"
else
    sudo -n /usr/bin/python3 -IS - "$(/usr/bin/id -u)" {grace}
fi
"#
    );
    for row in after.get("container-id").into_iter().flatten() {
        let mut fields = row.splitn(3, ' ');
        let (Some(kind), Some(id), Some(item)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if id.len() != 64
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || before
                .get("container")
                .is_some_and(|old| old.contains(item))
            || before
                .get("container-id")
                .is_some_and(|old| old.iter().any(|r| r.split_whitespace().nth(1) == Some(id)))
        {
            continue;
        }
        let engine = match kind {
            "docker" => "sudo -n docker",
            "podman" => "sudo -n podman",
            "user-podman" => "podman",
            _ => continue,
        };
        command.push_str(&format!("{engine} rm -f {id} >/dev/null || failed=1\n"));
    }
    command.push_str("test -z \"$failed\" )");
    exec(
        target,
        &command,
        include_bytes!("boxes/stop.py").to_vec(),
        4096,
        Duration::from_secs(grace + 90),
    )
    .await
    .is_ok_and(|ran| {
        ran.outcome == Outcome::Exited(0) && !ran.truncated && ran.stdout.trim() == "stopped"
    })
}

/// Credential locations found on the box. Paths only, never contents.
pub fn credentials(fingerprint: &Fingerprint) -> Vec<String> {
    fingerprint
        .get("cred")
        .map(|c| c.iter().cloned().collect())
        .unwrap_or_default()
}

fn label(category: &str) -> Option<&'static str> {
    Some(match category {
        "pkg" => "package",
        "unit" => "unit",
        "user" => "user",
        "group" => "group",
        "port" => "listening port",
        "serve" => "tailscale serve",
        "cron" => "cron",
        "container" => "container",
        "image" => "container image",
        "volume" => "container volume",
        "path" => "path",
        // os, limit and cred are facts, not cleanup items.
        _ => return None,
    })
}

// The key an observation is compared by. A same-key pair is a change.
fn key<'a>(category: &str, item: &'a str) -> &'a str {
    match category {
        "path" => item.rsplitn(4, ' ').last().unwrap_or(item),
        "pkg" | "user" => item.split(' ').next().unwrap_or(item),
        "group" => item.split(':').next().unwrap_or(item),
        _ => item,
    }
}

/// OS churn, excluded mechanically. These change on their own on a healthy
/// box; they are not a judgment about what an agent left behind.
const CHURN: &[&str] = &[
    "/etc/ld.so.cache",
    "/etc/adjtime",
    "/etc/resolv.conf",
    "/etc/mtab",
    "/etc/.pwd.lock",
    "/etc/.updated",
];
const HOME_CHURN: &[&str] = &[
    ".bash_history",
    ".zsh_history",
    ".python_history",
    ".node_repl_history",
    ".lesshst",
    ".viminfo",
    ".wget-hsts",
    ".sudo_as_admin_successful",
    // Each graphical login writes these.
    ".Xauthority",
    ".ICEauthority",
    ".xsession-errors",
    ".xsession-errors.old",
];

fn churn(category: &str, key: &str, home: Option<&str>) -> bool {
    category == "path"
        && (CHURN.contains(&key)
            || home.is_some_and(|home| {
                key.strip_prefix(home)
                    .and_then(|rest| rest.strip_prefix('/'))
                    .is_some_and(|name| HOME_CHURN.contains(&name))
            }))
}

pub fn home(fingerprint: &Fingerprint) -> Option<&str> {
    fingerprint
        .get("os")?
        .iter()
        .find_map(|item| item.strip_prefix("home="))
}

/// Only the owner can accept system drift. Homes, temporary files and
/// project data outside the system roots still need cleanup.
pub fn workspace_unchanged(before: &Fingerprint, after: &Fingerprint, owner: bool) -> bool {
    let (Some(old), Some(new), Some(account)) =
        (before.get("path"), after.get("path"), home(before))
    else {
        return false;
    };
    let workspace = Path::new(account);
    if !workspace.is_absolute() || home(after) != Some(account) {
        return false;
    }
    let system = [
        "/etc",
        "/opt",
        "/usr/local",
        "/var/cache",
        "/var/lib",
        "/var/local",
    ];
    old.symmetric_difference(new).all(|item| {
        let name = key("path", item);
        let path = Path::new(name);
        churn("path", name, Some(account))
            || (owner
                && !path.starts_with(workspace)
                && !workspace.starts_with(path)
                && system.iter().any(|root| path.starts_with(root)))
    })
}

/// A short, complete list of vanished temporary roots. Compare raw records
/// as well as display lines: a changed or recreated directory is not gone.
/// Legacy records contain counts, sizes and times, but no ownership or
/// purpose. Only the server owner can confirm these were disposable.
pub fn temporary_removals(before: &Fingerprint, after: &Fingerprint, seen: &[String]) -> bool {
    let (Some(old), Some(new), Some(account)) =
        (before.get("path"), after.get("path"), home(before))
    else {
        return false;
    };
    if !(1..=100).contains(&seen.len())
        || !credentials(after).is_empty()
        || !credentials(before).is_empty()
        || Some(account) != home(after)
        || !new.is_subset(old)
        || old.len() - new.len() != seen.len()
        || diff(before, after) != seen
    {
        return false;
    }
    old.difference(new).zip(seen).all(|(item, line)| {
        let path = key("path", item);
        let Some(name) = path
            .strip_prefix("/tmp/tmp")
            .or_else(|| path.strip_prefix("/var/tmp/tmp"))
        else {
            return false;
        };
        // Conventional mkdtemp and mktemp -d names, never a parent,
        // nested path, checkout, or the guest's own home.
        let generated = if let Some(suffix) = name.strip_prefix('.') {
            suffix.len() == 10 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        } else {
            name.len() == 8
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        };
        // The root plus at least one child distinguishes a vanished
        // directory tree from an individual file or a link.
        let mut fields = item[path.len()..].split_whitespace();
        generated
            && line == &format!("path removed: {path}")
            && !Path::new(account).starts_with(path)
            && fields
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .is_some_and(|n| n > 1)
            && fields.next().is_some_and(|n| n.parse::<u64>().is_ok())
            && fields
                .next()
                .is_some_and(|n| n.parse::<f64>().is_ok_and(f64::is_finite))
            && fields.next().is_none()
    })
}

/// What appeared, disappeared or changed between two fingerprints, as short
/// lines for the agent that holds the box. Excludes facts and OS churn.
pub fn diff(before: &Fingerprint, after: &Fingerprint) -> Vec<String> {
    comparison(before, after, |_, _| false)
}

/// A service the system starts on demand, all of it from packages that were
/// there before.
fn on_demand(item: &str, before: &Fingerprint, after: &Fingerprint) -> bool {
    let known = |package| {
        let packages = before.get("pkg");
        packages.is_some_and(|all| all.iter().any(|p| key("pkg", p) == package))
    };
    after.get("demand").into_iter().flatten().any(|row| {
        row.split_once(' ').is_some_and(|(unit, packages)| {
            item.strip_suffix(" running") == Some(unit) && packages.split(' ').all(known)
        })
    })
}

/// The program and address of a listener on a port the system chose. After a
/// boot it is another one.
fn chosen(item: &str) -> Option<(&str, &str)> {
    let (socket, program) = item.rsplit_once(' ')?;
    let (address, port) = socket.rsplit_once(':')?;
    (port.parse::<u16>().ok()? >= 32768).then_some((address, program))
}

fn comparison(
    before: &Fingerprint,
    after: &Fingerprint,
    ignore: impl Fn(&str, &str) -> bool,
) -> Vec<String> {
    let home = home(after).or_else(|| home(before));
    let empty = BTreeSet::new();
    let categories: BTreeSet<_> = before.keys().chain(after.keys()).collect();
    let mut lines = Vec::new();
    for category in categories {
        let Some(name) = label(category) else {
            continue;
        };
        let index = |set: &BTreeSet<String>| -> BTreeMap<String, String> {
            set.iter()
                .filter(|item| {
                    let k = key(category, item);
                    !churn(category, k, home) && !ignore(category, k)
                })
                .map(|item| (key(category, item).to_owned(), item.clone()))
                .collect()
        };
        let old = index(before.get(category).unwrap_or(&empty));
        let new = index(after.get(category).unwrap_or(&empty));
        // Each port that is gone accounts for one new one.
        let mut gone: Vec<_> = old.keys().filter(|k| !new.contains_key(*k)).collect();
        let mut replaces = |item: &str| {
            let same = |old: &&String| chosen(item).is_some() && chosen(old) == chosen(item);
            let found = gone.iter().position(same);
            found.map(|i| gone.swap_remove(i)).is_some()
        };
        for (k, item) in &new {
            match old.get(k) {
                None if category == "unit" && on_demand(item, before, after) => {}
                None if category == "port" && replaces(item) => {}
                None => lines.push(format!("{name} added: {}", shown(category, k, item))),
                Some(previous) if previous != item => {
                    lines.push(match category.as_str() {
                        "pkg" => format!("{name} changed: {previous} → {item}"),
                        _ => format!("{name} changed: {}", shown(category, k, item)),
                    });
                }
                Some(_) => {}
            }
        }
        for (k, item) in &old {
            if !new.contains_key(k) {
                lines.push(format!("{name} removed: {}", shown(category, k, item)));
            }
        }
    }
    lines
}

// Path digests are counts and times; show the path only.
fn shown<'a>(category: &str, key: &'a str, item: &'a str) -> &'a str {
    if category == "path" { key } else { item }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn print(lines: &[&str]) -> Fingerprint {
        parse(&(lines.join("\n") + "\ndone\tok\n")).unwrap()
    }

    #[test]
    fn parse_requires_the_end_line() {
        assert!(parse("pkg\tbash 5.2\n").is_none());
        let fp = print(&["pkg\tbash 5.2", "garbage", "os\thome=/home/sf-test"]);
        assert_eq!(fp["pkg"].len(), 1);
        assert_eq!(home(&fp), Some("/home/sf-test"));
    }

    #[test]
    fn only_the_owner_can_accept_system_paths_outside_the_workspace() {
        let before = print(&["os\thome=/var/lib/test/user", "path\t/etc/hosts 1 4 5.0"]);
        let mut after = before.clone();
        after
            .get_mut("path")
            .unwrap()
            .insert("/var/lib/systemd 2 0 1.0".into());
        assert!(workspace_unchanged(&before, &after, true));
        assert!(!workspace_unchanged(&before, &after, false));
        for path in [
            "/var/lib/test/user/work",
            "/var/lib/test",
            "/root/.cache",
            "/var/tmp/work",
            "/opt-other",
        ] {
            let mut dirty = after.clone();
            dirty
                .get_mut("path")
                .unwrap()
                .insert(format!("{path} 2 1 1.0"));
            assert!(!workspace_unchanged(&before, &dirty, true), "{path}");
        }
        after.remove("os");
        assert!(!workspace_unchanged(&before, &after, true));
    }

    #[test]
    fn what_the_system_starts_by_itself_is_no_change() {
        let before = print(&[
            "os\thome=/home/example",
            "pkg\tsystemd 255",
            "unit\tsshd.service running",
            "port\ttcp 127.0.0.1:41235 containerd",
            "port\ttcp 127.0.0.1:8080 example",
        ]);
        let boot = [
            "os\thome=/home/example",
            "uptime\t12",
            "pkg\tsystemd 255",
            "unit\tsshd.service running",
            "unit\tsystemd-hostnamed.service running",
            "demand\tsystemd-hostnamed.service systemd systemd",
            "port\ttcp 127.0.0.1:38001 containerd",
            "port\ttcp 127.0.0.1:8080 example",
            "path\t/home/example/.Xauthority 1 50 5.0",
        ];
        assert_eq!(
            diff(&before, &print(&boot)),
            ["listening port removed: tcp 127.0.0.1:41235 containerd"]
        );
        // What a job installed or left running, and a second listener.
        let mut job = boot.to_vec();
        job.extend([
            "pkg\texample-job 1",
            "unit\texample-job.service running",
            "demand\texample-job.service example-job",
            "unit\texample-left.service running",
            "unit\texample-drop.service running",
            "demand\texample-drop.service systemd example-job",
            "port\ttcp 127.0.0.1:38002 containerd",
            "port\ttcp 127.0.0.1:8081 example",
        ]);
        assert_eq!(
            diff(&before, &print(&job)),
            [
                "package added: example-job 1",
                "listening port added: tcp 127.0.0.1:38002 containerd",
                "listening port added: tcp 127.0.0.1:8081 example",
                "listening port removed: tcp 127.0.0.1:41235 containerd",
                "unit added: example-drop.service running",
                "unit added: example-job.service running",
                "unit added: example-left.service running",
            ]
        );
    }

    #[test]
    fn owner_review_requires_complete_disappeared_temporary_roots() {
        let after = print(&["os\thome=/home/test", "path\t/etc/os-release 1 4 5.0"]);
        let removed = |name: &str, size: &str| {
            let mut before = after.clone();
            before
                .get_mut("path")
                .unwrap()
                .insert(format!("{name} {size}"));
            before
        };
        let old = removed("/tmp/tmpabc0_123", "2 30 55.0");
        let seen = diff(&old, &after);
        assert!(temporary_removals(&old, &after, &seen));
        assert!(!workspace_unchanged(&old, &after, true));
        assert!(!temporary_removals(&old, &after, &[]));
        for path in [
            "/tmp/worktree",
            "/home/test/work/tmpabc0_123",
            "/tmp/tmpabc0_123/.git",
            "/srv/tmpabc0_123",
        ] {
            let before = removed(path, "2 30 55.0");
            assert!(!temporary_removals(&before, &after, &diff(&before, &after)));
        }
        for item in ["1 30 55.0", "2 30 bad"] {
            assert!(!temporary_removals(
                &removed("/tmp/tmpabc0_123", item),
                &after,
                &seen
            ));
        }
        let mut many = old.clone();
        for n in 0..100 {
            many.get_mut("path")
                .unwrap()
                .insert(format!("/tmp/tmp{n:08} 2 4 1.0"));
        }
        let all = diff(&many, &after);
        assert!(!temporary_removals(&many, &after, &all));
        assert!(!temporary_removals(&many, &after, &all[..100]));
        assert!(parse(&format!("path\t{}\ndone\tok\n", "x".repeat(2050))).is_none());
    }

    #[test]
    fn remove_guest_copies_not_a_shared_tool_or_another_accounts_workspace() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let home = root.join("home/sf-test");
        let cache = home.join(".cache/subfloor/test-files/old/files");
        let paired = home.join(".sf-tests/1234abcd");
        let tool = home.join(".cache/tool");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::create_dir_all(&paired).unwrap();
        std::fs::write(cache.join("old"), "private").unwrap();
        std::fs::write(paired.join("input"), "private").unwrap();
        std::fs::write(&tool, "shared").unwrap();
        let tidy = |mode: &str| {
            std::process::Command::new("/bin/sh")
                .args(["-c", &format!("sudo() {{ shift; \"$@\"; }}\n{TIDY}")])
                .args(["sh", mode])
                .env_clear()
                .env("HOME", &home)
                .env("SF_BOX_ROOT", root)
                .env("PATH", "/usr/bin:/bin")
                .output()
                .unwrap()
                .status
                .success()
        };
        assert!(!tidy("inspect"));
        let state = home.join(".config/subfloor-next");
        std::fs::create_dir_all(&state).unwrap();
        let lock = std::fs::File::create(state.join("runner.lock")).unwrap();
        lock.try_lock().unwrap();
        assert!(!tidy("remove"));
        assert!(cache.exists() && paired.exists());
        // A concurrent fork can still have a copy of the descriptor until exec.
        lock.unlock().unwrap();
        assert!(tidy("remove"));
        assert!(!cache.exists() && !paired.exists());
        assert!(tidy("inspect"));
        let other = root.join("home/another/.sf-tests");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("input"), "private").unwrap();
        assert!(!tidy("remove"));
        assert!(other.join("input").exists());
        std::fs::remove_file(other.join("input")).unwrap();
        std::os::unix::fs::symlink(&home, home.join(".cache/subfloor/test-files")).unwrap();
        assert!(!tidy("remove"));
        assert!(tool.exists());
    }

    /// A loan's folder, a kept one and the settings of a checkout may all
    /// point at another checkout on the box. No cleanup goes there.
    #[test]
    fn cleaning_never_follows_a_link_out_of_the_loan() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home/sf-test");
        let shell = |script: &str, args: &[&str]| {
            std::process::Command::new("/bin/sh")
                .args(["-c", script, "sh"])
                .args(args)
                .stdin(std::process::Stdio::null())
                .env_clear()
                .env("HOME", &home)
                .env("SF_BOX_ROOT", &root)
                .env("PATH", "/usr/bin:/bin")
                .status()
                .unwrap()
                .success()
        };
        let id = "0123456789ab";
        let tidy_with = |most: &str| {
            let script = format!("sudo() {{ shift; \"$@\"; }}\n{TIDY}");
            shell(&script, &["remove", id, "", id, most, "2048"])
        };
        let checkout = |dir: &str| {
            let make = r#"set -e; mkdir -p "$1/target"; cd "$1"; git init -q; echo /target/ > .gitignore
                touch target/CACHEDIR.TAG target/object notes"#;
            assert!(shell(make, &[dir]));
        };
        for folder in ["fake-state", "home/sf-test/work"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let free = |bytes: &str| std::fs::write(root.join("fake-state/free"), bytes).unwrap();
        free("2097152");
        let other = home.join("other");
        checkout(other.to_str().unwrap());
        let whole = || {
            let there = |name: &str| other.join(name).exists();
            there(".git/HEAD") && there("notes") && there("target/object")
        };
        let work = home.join("work").join(id);
        let kept = home.join(KEPT).join(id);

        std::os::unix::fs::symlink(&other, &work).unwrap();
        assert!(!tidy_with("99999") && whole());
        std::fs::remove_file(&work).unwrap();

        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&other, &kept).unwrap();
        let send = unpack(
            &format!("\"$HOME/work/{id}\""),
            &format!("\"$HOME/{KEPT}/{id}\""),
            "refs/x",
        );
        assert!(!shell(&send, &[]) && whole());
        assert!(!work.is_symlink(), "a send took the link for a checkout");
        assert!(!tidy_with("99999") && whole());
        std::fs::remove_file(&kept).unwrap();

        checkout(work.to_str().unwrap());
        let set = r#"cd "$1" && git config core.worktree "$2""#;
        assert!(shell(
            set,
            &[work.to_str().unwrap(), other.to_str().unwrap()]
        ));
        assert!(tidy_with("99999") && whole());
        assert!(kept.join("target/object").exists() && !kept.join("notes").exists());

        // Too large, or too little space for what else has to be cleared up.
        assert!(tidy_with("1") && !kept.exists());
        checkout(work.to_str().unwrap());
        free("2097151");
        assert!(tidy_with("99999") && !kept.exists() && !work.exists());
        assert!(whole());
    }

    #[test]
    fn scratch_reuses_archives_without_sharing_writes_or_copying_sign_ins() {
        let home = tempfile::tempdir().unwrap();
        let script = format!(
            r#"set -eu
            mkdir -p .cargo/registry/cache .cargo/registry/src .npm/_cacache/content-v2
            echo keep > .cargo/registry/cache/warm.crate
            echo keep > .npm/_cacache/content-v2/warm
            echo unpacked > .cargo/registry/src/source
            echo private > .cargo/credentials.toml
            ln -s "$HOME/.cargo/credentials.toml" .cargo/registry/cache/redirect
            {SCRATCH}
            test ! -e "$CARGO_HOME/credentials.toml"
            test ! -e "$CARGO_HOME/registry/cache/redirect"
            test ! -L "$CARGO_HOME/registry/cache/redirect"
            test ! -e "$CARGO_HOME/registry/src/source"
            test "$(cat "$CARGO_HOME/registry/cache/warm.crate")" = keep
            test "$(cat "$npm_config_cache/_cacache/content-v2/warm")" = keep
            echo replaced > "$CARGO_HOME/registry/cache/warm.crate"
            echo replaced > "$npm_config_cache/_cacache/content-v2/warm"
            test "$(cat .cargo/registry/cache/warm.crate)" = keep
            test "$(cat .npm/_cacache/content-v2/warm)" = keep
            test "$(cat .cargo/credentials.toml)" = private"#
        );
        let result = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .current_dir(home.path())
            .env_clear()
            .env("HOME", home.path().canonicalize().unwrap())
            .env("PATH", "/usr/bin:/bin")
            .status()
            .unwrap();
        assert!(result.success());
    }

    #[test]
    fn cache_drift_and_paths_with_spaces_are_not_hidden() {
        let before = print(&[
            "os\thome=/home/sf-test",
            "path\t/home/sf-test/.cache 1 11 22",
            "path\t/home/sf-test/App A 1 11 22",
            "path\t/home/sf-test/App B 1 11 22",
        ]);
        let after = print(&[
            "os\thome=/home/sf-test",
            "path\t/home/sf-test/.cache 2 11 22",
            "path\t/home/sf-test/App B 1 11 22",
        ]);
        assert_eq!(
            diff(&before, &after),
            [
                "path changed: /home/sf-test/.cache",
                "path removed: /home/sf-test/App A",
            ]
        );
    }

    #[test]
    fn diff_reports_added_removed_and_changed() {
        let before = print(&[
            "os\thome=/home/sf-test",
            "pkg\tbash 5.2",
            "pkg\tcurl 8.0",
            "path\t/etc/nginx 3 10 30",
            "port\ttcp 0.0.0.0:22 sshd",
            "group\twheel:sf-test",
        ]);
        let after = print(&[
            "os\thome=/home/sf-test",
            "pkg\tbash 5.3",
            "pkg\tnginx 1.24",
            "path\t/etc/nginx 4 12 40",
            "path\t/opt/app 1 1 1",
            "port\ttcp 0.0.0.0:22 sshd",
            "port\ttcp 0.0.0.0:8080 python3",
            "group\twheel:sf-test,other",
            "cred\t/home/sf-test/.env",
            "limit\tsudo",
        ]);
        let lines = diff(&before, &after);
        assert_eq!(
            lines,
            vec![
                "group changed: wheel:sf-test,other",
                "path changed: /etc/nginx",
                "path added: /opt/app",
                "package changed: bash 5.2 → bash 5.3",
                "package added: nginx 1.24",
                "package removed: curl 8.0",
                "listening port added: tcp 0.0.0.0:8080 python3",
            ]
        );
        assert!(diff(&after, &after).is_empty());
        assert_eq!(credentials(&after), vec!["/home/sf-test/.env"]);
    }

    #[test]
    fn churn_is_excluded_mechanically() {
        let before = print(&[
            "os\thome=/home/sf-test",
            "path\t/etc/ld.so.cache 1 1 1",
            "path\t/home/sf-test/.bash_history 1 1 1",
        ]);
        let after = print(&[
            "os\thome=/home/sf-test",
            "path\t/etc/ld.so.cache 1 9 9",
            "path\t/home/sf-test/.bash_history 1 9 9",
            "path\t/home/sf-test/.lesshst 1 9 9",
            "path\t/home/sf-test/project 1 9 9",
            "path\t/opt/subfloor 812 401000000 9",
        ]);
        assert_eq!(
            diff(&before, &after),
            vec![
                "path added: /home/sf-test/project",
                "path added: /opt/subfloor"
            ]
        );
    }

    #[test]
    fn device_refuses_production_and_untagged() {
        let status = |tags: Value, online: bool| {
            json!({"BackendState":"Running","Self":{"ID":"server"},"Peer":{"k":{"ID":"box-id","DNSName":"box.example.ts.net.",
                "HostName":"box","Tags":tags,"Online":online}}})
        };
        assert_eq!(
            device(&status(json!(["tag:sf-test"]), true), "box.example.ts.net"),
            Ok(())
        );
        assert_eq!(
            device(
                &status(json!(["tag:sf-test", "tag:prod-db"]), true),
                "box.example.ts.net"
            ),
            Err(PRODUCTION)
        );
        assert_eq!(
            device(&status(json!(["tag:sf-dev"]), true), "box.example.ts.net"),
            Err(MISSING_TAG)
        );
        assert_eq!(
            device(&status(json!(["tag:sf-test"]), false), "box"),
            Err("The test box is offline.")
        );
        assert_eq!(
            device(&status(json!(["tag:sf-test"]), true), "other"),
            Err(MISSING)
        );
    }

    #[test]
    fn alias_cannot_rebind_a_box_or_override_withdrawal() {
        let status = json!({"BackendState":"Running","Self":{"ID":"server"},
          "Peer":{"a":{"ID":"first","HostName":"guest","DNSName":"box.example.ts.net.",
                    "TailscaleIPs":["100.64.1.1"],"Online":true,"Tags":[TEST_TAG]}}});
        let target = Target {
            address: "guest".into(),
            account: "sf-test".into(),
            peer_id: Some("first".into()),
        };
        for alias in ["100.64.1.1", "box", "guest", "BOX.example.ts.net"] {
            assert_eq!(identity(&status, alias), Ok("first"));
        }
        assert_eq!(authorize(&status, &target), Ok(true));
        for change in [
            json!({"Tags":[]}),
            json!({"Tags":[TEST_TAG,"tag:production"]}),
            json!({"ID":"server"}),
            json!({"ID":"other"}),
            json!({"ID":null}),
        ] {
            let mut changed = status.clone();
            changed["Peer"]["a"]
                .as_object_mut()
                .unwrap()
                .extend(change.as_object().unwrap().clone());
            assert!(authorize(&changed, &target).is_err());
        }
        let mut renamed = status.clone();
        renamed["Peer"]["a"]["HostName"] = json!("renamed");
        renamed["Peer"]["a"]["DNSName"] = json!("renamed.example.ts.net.");
        assert_eq!(authorize(&renamed, &target), Ok(true));
        renamed["Peer"]["b"] = json!({"ID":"other","HostName":"guest","Tags":[TEST_TAG]});
        assert_eq!(authorize(&renamed, &target), Err(WRONG_ID));
        let mut bad = status.clone();
        bad["Self"] = Value::Null;
        assert!(authorize(&bad, &target).is_err());
        bad = status;
        bad["Peer"]["b"] = json!({"ID":"other","HostName":"guest","Tags":[]});
        assert_eq!(authorize(&bad, &target), Err(AMBIGUOUS));
    }

    #[test]
    fn agent_words_stay_words() {
        let argv = ["sh", "-c", "echo 'hi' $HOME; exit 3"].map(String::from);
        assert_eq!(
            agent_command(&argv),
            r#"( 'sh' '-c' 'echo '\''hi'\'' $HOME; exit 3' )"#
        );
        assert!(valid_account("sf-test") && !valid_account("-oProxy") && !valid_account("Root"));
        assert_eq!(route(&json!({"HostName":"-oProxyCommand=x"})), None);
    }

    #[test]
    fn marker_is_found_and_hidden() {
        let mark = "SFEXIT-abc";
        let err = Captured {
            head: b"warning\n\nSFEXIT-abc 7\n".to_vec(),
            tail: b"warning\n\nSFEXIT-abc 7\n".to_vec(),
            truncated: false,
        };
        let ended = finish(err, mark);
        assert_eq!((ended.code, ended.text.as_str()), (Some(7), "warning\n"));
        let lost = |text: &[u8]| Captured {
            head: text.to_vec(),
            tail: text.to_vec(),
            truncated: false,
        };
        let never = finish(lost(b"partial"), mark);
        assert!(!never.started && never.code.is_none());
        let begun = finish(lost(b"profile noise\nSFEXIT-abc start\npartial"), mark);
        assert!(begun.started && begun.code.is_none() && begun.text == "partial");
        let quiet = finish(lost(b"SFEXIT-abc start\n\nSFEXIT-abc 0\n"), mark);
        assert_eq!((quiet.code, quiet.text.as_str()), (Some(0), ""));
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("/usr/bin/git")
            .current_dir(dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    #[tokio::test]
    async fn put_ships_history_and_uncommitted_work_as_a_bundle() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("app.py"), "one\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "first"]);
        std::fs::write(repo.join("app.py"), "two\n").unwrap();
        git(&repo, &["commit", "-qam", "second"]);
        let head = git(&repo, &["rev-parse", "HEAD"]);

        let clean = bundle(&repo, tmp.path()).await.unwrap();
        assert_eq!(clean.commit, head);
        assert!(!clean.uncommitted);

        std::fs::write(repo.join("app.py"), "three\n").unwrap();
        std::fs::write(repo.join("new.txt"), "untracked\n").unwrap();
        let dirty = bundle(&repo, tmp.path()).await.unwrap();
        assert!(dirty.uncommitted && dirty.commit != head);
        // The private ref never outlives the bundle.
        assert_eq!(git(&repo, &["for-each-ref", "refs/subfloor"]), "");

        // What the box does with it, minus the transport.
        let file = dirty.file.path();
        let unpack = unpack("\"$WORK\"", "\"$KEPT\"", &dirty.reference);
        let out = std::process::Command::new("/bin/sh")
            .args(["-c", &unpack])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", tmp.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("WORK", tmp.path().join("box/work"))
            .stdin(std::fs::File::open(file).unwrap())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), dirty.commit);
        let work = tmp.path().join("box/work");
        assert_eq!(
            std::fs::read_to_string(work.join("app.py")).unwrap(),
            "three\n"
        );
        assert_eq!(
            std::fs::read_to_string(work.join("new.txt")).unwrap(),
            "untracked\n"
        );
        assert_eq!(git(&work, &["rev-parse", "HEAD~1"]), head);
        assert_eq!(
            git(&work, &["log", "--format=%s"]),
            "Uncommitted changes from the run\nsecond\nfirst"
        );
        assert_eq!(git(&work, &["remote"]), "");
        assert_eq!(git(&work, &["status", "--porcelain"]), "");
    }
}
