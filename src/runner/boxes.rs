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

const SCRIPT: &str = include_str!("boxes/fingerprint.sh");
pub const TEST_TAG: &str = "tag:sf-test";

/// Where the host reaches one box. Both values come from owner-onboarded
/// records, never from a model or the browser.
#[derive(Clone, Debug)]
pub struct Target {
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
pub fn device(overview: &Value, address: &str) -> Result<(), &'static str> {
    if !tagged(overview, address)? {
        return Err("The test box is offline.");
    }
    Ok(())
}

/// The same checks without requiring the device to be online, for a VM that
/// is powered off between runs. Ok(online) when the device qualifies.
pub fn tagged(overview: &Value, address: &str) -> Result<bool, &'static str> {
    if overview["BackendState"] != "Running" {
        return Err("Connect the server to Tailscale first.");
    }
    let wanted = address.trim_end_matches('.');
    let mut peers = overview["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.values())
        .filter(|p| {
            ["DNSName", "HostName"].iter().any(|field| {
                p[*field]
                    .as_str()
                    .is_some_and(|v| v.trim_end_matches('.').eq_ignore_ascii_case(wanted))
            })
        });
    let Some(peer) = peers.next() else {
        return Err("The test box is not on the tailnet.");
    };
    if peers.next().is_some() {
        return Err("Several devices match this test box.");
    }
    if super::dev::production(peer) {
        return Err("Production devices cannot be test boxes.");
    }
    if !peer["Tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|t| t == TEST_TAG))
    {
        return Err("The device must carry tag:sf-test.");
    }
    Ok(peer["Online"].as_bool() == Some(true))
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
    let mut sources = Vec::new();
    for (line, file, size) in files {
        let source = tokio::fs::File::open(file).await?;
        ensure!(
            source.metadata().await?.len() == *size,
            "the file changed size"
        );
        sources.push((line.clone(), source, *size));
    }
    run_on(target, remote, Input::Files(sources), limit, wait).await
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
    Files(Vec<(String, tokio::fs::File, u64)>),
}

/// The Tailscale SSH client for one box, still without a remote command.
/// `tailscale ssh` hands what follows the name to OpenSSH. That finds the
/// account's own `~/.ssh` whatever HOME says, so it is told to leave the
/// settings and keys there alone: Tailscale's sign-in needs neither.
pub fn connect(target: &Target) -> Result<tokio::process::Command> {
    ensure!(
        valid_account(&target.account) && valid_address(&target.address),
        "invalid test box target"
    );
    let mut cmd = client::tailscale();
    cmd.arg("ssh")
        .arg(format!("{}@{}", target.account, target.address))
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
    let line = format!("echo {mark} start >&2; {remote}; printf '\\n%s %s\\n' {mark} \"$?\" >&2");
    let mut cmd = connect(target)?;
    cmd.arg(line)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            Fault::Client.log(&e.to_string());
            return Ok(Ran {
                outcome: Outcome::NotStarted(Fault::Client),
                stdout: String::new(),
                stderr: String::new(),
                truncated: false,
            });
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
                for (line, file, size) in files {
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

fn valid_address(address: &str) -> bool {
    address.len() <= 253
        && address
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && address
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-.".contains(&c))
}

/// The host-owned directory a `put` writes to. Named from the project ID,
/// never from user text.
pub fn work_dir(project: uuid::Uuid) -> String {
    format!("\"$HOME/work/{}\"", &project.simple().to_string()[..12])
}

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

async fn git_line(worktree: &Path, args: &[&str]) -> Result<String> {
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

/// The box-side unpack: a fresh git checkout of the bundle's one ref in the
/// work dir. It prints the checked-out commit. No remote is configured.
fn unpack(dir: &str, reference: &str) -> String {
    format!(
        "( set -e; b=$(mktemp); trap 'rm -f \"$b\"' EXIT; cat > \"$b\"; rm -rf -- {dir}; mkdir -p -- {dir}; \
         cd {dir}; git -c init.defaultBranch=main init -q; \
         git fetch -q --no-tags \"$b\" '+{reference}:refs/heads/work'; \
         git -c advice.detachedHead=false checkout -q work; git rev-parse HEAD )"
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
    // Ten minutes, and a second for every further megabyte: a slow line may
    // take its time, a dead one is noticed.
    let ran = exec_file(
        target,
        &unpack(&dir, &bundle.reference),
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

/// Remove what the host itself put on the box during a lease.
pub async fn tidy(target: &Target, project: uuid::Uuid) -> Result<Outcome> {
    let dir = work_dir(project);
    let remote = format!("rm -rf -- {dir}; rmdir -- \"$HOME/work\" 2>/dev/null; true");
    Ok(
        exec(target, &remote, vec![], 4096, Duration::from_secs(120))
            .await?
            .outcome,
    )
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
        "pkg" | "path" | "user" => item.split(' ').next().unwrap_or(item),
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
    ".cache",
];

/// What the host itself installs and keeps on a box: the add-on components
/// under /opt/subfloor. Never a leftover of the agent that held the box.
const HOST_OWNED: &[&str] = &["/opt/subfloor"];

fn churn(category: &str, key: &str, home: Option<&str>) -> bool {
    category == "path"
        && (CHURN.contains(&key)
            || HOST_OWNED.contains(&key)
            || home.is_some_and(|home| {
                key.strip_prefix(home)
                    .and_then(|rest| rest.strip_prefix('/'))
                    .is_some_and(|name| HOME_CHURN.contains(&name))
            }))
}

fn home(fingerprint: &Fingerprint) -> Option<&str> {
    fingerprint
        .get("os")?
        .iter()
        .find_map(|item| item.strip_prefix("home="))
}

/// What appeared, disappeared or changed between two fingerprints, as short
/// lines for the agent that holds the box. Excludes facts and OS churn.
pub fn diff(before: &Fingerprint, after: &Fingerprint) -> Vec<String> {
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
                .filter(|item| !churn(category, key(category, item), home))
                .map(|item| (key(category, item).to_owned(), item.clone()))
                .collect()
        };
        let old = index(before.get(category).unwrap_or(&empty));
        let new = index(after.get(category).unwrap_or(&empty));
        for (k, item) in &new {
            match old.get(k) {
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
            vec!["path added: /home/sf-test/project"]
        );
    }

    #[test]
    fn device_refuses_production_and_untagged() {
        let status = |tags: Value, online: bool| {
            json!({"BackendState":"Running","Peer":{"k":{"DNSName":"box.example.ts.net.",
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
            Err("Production devices cannot be test boxes.")
        );
        assert_eq!(
            device(&status(json!(["tag:sf-dev"]), true), "box.example.ts.net"),
            Err("The device must carry tag:sf-test.")
        );
        assert_eq!(
            device(&status(json!(["tag:sf-test"]), false), "box"),
            Err("The test box is offline.")
        );
        assert_eq!(
            device(&status(json!(["tag:sf-test"]), true), "other"),
            Err("The test box is not on the tailnet.")
        );
    }

    #[test]
    fn agent_words_stay_words() {
        let argv = ["sh", "-c", "echo 'hi' $HOME; exit 3"].map(String::from);
        assert_eq!(
            agent_command(&argv),
            r#"( 'sh' '-c' 'echo '\''hi'\'' $HOME; exit 3' )"#
        );
        assert!(valid_account("sf-test") && !valid_account("-oProxy") && !valid_account("Root"));
        assert!(valid_address("box.example.ts.net") && !valid_address("-oProxyCommand=x"));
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
        let unpack = unpack("\"$WORK\"", &dirty.reference);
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
