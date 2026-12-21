//! The host's only way onto a test box: Tailscale SSH as the box account,
//! to a device picked from the live tagged list. No keys, no typed address
//! and no known_hosts. Agents reach this through the lease owner only.
use super::process::{self, ProcessGroup};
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

fn tailscale() -> std::path::PathBuf {
    super::dev::program("SF_TAILSCALE", "/usr/bin/tailscale")
}

/// The live tailnet view. The same program `tagged_devices` reads.
pub async fn status() -> Result<Value> {
    let mut cmd = process::command(&tailscale(), Path::new("/"));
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
    if peer["Online"].as_bool() != Some(true) {
        return Err("The test box is offline.");
    }
    Ok(())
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
    /// The connection ended before the host saw the command finish.
    Uncertain,
    /// The host stopped waiting. The command may still be running.
    TimedOut,
}

#[derive(Debug)]
pub struct Ran {
    pub outcome: Outcome,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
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

/// Find the host's completion line and remove it from what the agent sees.
fn finish(stderr: Captured, mark: &str) -> (Option<i32>, String) {
    let tail = String::from_utf8_lossy(&stderr.tail);
    let code = tail.lines().rev().find_map(|line| {
        line.strip_prefix(mark)
            .and_then(|rest| rest.trim().parse::<i32>().ok())
    });
    let mut text = String::from_utf8_lossy(&stderr.head).into_owned();
    if let Some(at) = text.rfind(&format!("\n{mark} ")) {
        text.truncate(at);
    } else if text.starts_with(&format!("{mark} ")) {
        text.clear();
    }
    (code, text)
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
    ensure!(
        valid_account(&target.account) && valid_address(&target.address),
        "invalid test box target"
    );
    let mark = marker();
    let line = format!("{remote}; printf '\\n%s %s\\n' {mark} \"$?\" >&2");
    let mut cmd = process::command(&tailscale(), Path::new("/"));
    cmd.arg("ssh")
        .arg(format!("{}@{}", target.account, target.address))
        .arg(line)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().context("Cannot start tailscale ssh")?;
    let _group = ProcessGroup(child.id().context("missing child PID")? as i32);
    let mut stdin = child.stdin.take().context("no stdin")?;
    let stdout = child.stdout.take().context("no stdout")?;
    let stderr = child.stderr.take().context("no stderr")?;
    let send = async move {
        let _ = stdin.write_all(&input).await;
        drop(stdin);
        Ok::<_, std::io::Error>(())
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
    let (out, err, _status) = result?;
    let truncated = out.truncated || err.truncated;
    let (code, stderr) = finish(err, &mark);
    Ok(Ran {
        outcome: code.map_or(Outcome::Uncertain, Outcome::Exited),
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

/// Ship a snapshot of the run's worktree, without `.git`, into the work dir.
pub async fn put(target: &Target, worktree: &Path, project: uuid::Uuid) -> Result<Outcome> {
    let tree = super::job_tree(worktree, true).await?;
    let mut cmd = super::git::git(worktree);
    cmd.args(["archive", "--format=tar", &tree]);
    let (status, tar, _) =
        process::execute(&mut cmd, &[], |p| process::capture(p, 256 * 1024 * 1024)).await?;
    ensure!(
        status.success() && !tar.truncated,
        "Cannot archive the worktree"
    );
    let dir = work_dir(project);
    let remote = format!("rm -rf -- {dir} && mkdir -p -- {dir} && tar -xf - -C {dir}");
    let ran = exec(
        target,
        &remote,
        tar.bytes,
        16 * 1024,
        Duration::from_secs(600),
    )
    .await?;
    Ok(ran.outcome)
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
pub async fn fingerprint(target: &Target) -> Result<Fingerprint> {
    let ran = exec(
        target,
        "sh -s",
        SCRIPT.as_bytes().to_vec(),
        8 * 1024 * 1024,
        Duration::from_secs(180),
    )
    .await?;
    ensure!(
        ran.outcome == Outcome::Exited(0) && !ran.truncated,
        "fingerprint incomplete"
    );
    parse(&ran.stdout).context("fingerprint incomplete")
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

fn churn(category: &str, key: &str, home: Option<&str>) -> bool {
    category == "path"
        && (CHURN.contains(&key)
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
        assert_eq!(finish(err, mark), (Some(7), "warning\n".to_owned()));
        let lost = Captured {
            head: b"partial".to_vec(),
            tail: b"partial".to_vec(),
            truncated: false,
        };
        assert_eq!(finish(lost, mark).0, None);
    }
}
