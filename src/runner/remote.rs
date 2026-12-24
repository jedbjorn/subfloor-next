//! One command on another machine, over an SSH connection the host opens
//! (`dev::Machine::connect`, `boxes::connect`). The command travels on the
//! connection's input once the machine has answered, never in a remote
//! command line: no login shell has to parse it, and a machine that did not
//! answer never saw it. That input stays open while the command runs: when the
//! host lets go of the connection, the script that started the command ends it
//! and everything it started (`remote/run.sh`, `remote/run.ps1`).
//! On Windows closed input never shows, so there the script watches the SSH
//! session's own process instead.
//!
//! The same holds after a normal end: what a command started ends with it. On
//! Linux its children are known by the `SF_COMMAND` they inherit, even in a
//! session of their own; elsewhere only its process group is. On Windows,
//! OpenSSH keeps a session's processes in a job object that ends with the
//! script. What a service manager starts is not a child, and stays.
//!
//! Output goes to an unlinked file, so a long build costs no memory and
//! nothing on disk can be read around the scrubber.
use super::{
    client::Fault,
    process::{self, ProcessGroup},
};
use crate::vault::scrub;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fs::File,
    future::Future,
    os::unix::fs::FileExt,
    process::Stdio,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

const POSIX: &str = include_str!("remote/run.sh");
const WINDOWS: &str = include_str!("remote/run.ps1");
/// How long the machine may take to end what a finished command left running
/// (`run.sh` asks, waits 3 seconds, then kills).
const DRAIN: Duration = Duration::from_secs(5);
/// The size any file a host process writes may reach (`process::command`).
const FILE_LIMIT: u64 = 256 * 1024 * 1024;
/// Read on both sides of a window, so a value cut by its edge is still seen
/// whole.
const MARGIN: u64 = 16 * 1024;

/// How a command ended, as far as the host saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Exited(i32),
    /// The connection never came about, so the command was never sent.
    NotStarted(Fault),
    /// The connection ended first: its effect is unknown.
    Lost,
    Stopped,
}

/// What a command printed, standard error included.
pub(crate) struct Log {
    file: File,
    state: Mutex<State>,
}

#[derive(Clone, Copy, Default)]
struct State {
    /// Bytes in the file.
    kept: u64,
    /// Printed past `FILE_LIMIT` and dropped.
    dropped: u64,
    /// The last line is whole: its line break came, but the reader still
    /// holds it, since it could begin the end marker.
    whole: bool,
    done: bool,
}

/// One piece of a log, scrubbed.
pub(crate) struct Window {
    pub text: String,
    /// The same bytes as they were printed, for the exposure scanner only.
    pub raw: String,
    pub from: u64,
    pub to: u64,
    pub total: u64,
    pub dropped: u64,
}

impl Log {
    pub(crate) fn new() -> Result<Self> {
        let folder = super::scratch::create()?;
        Ok(Self {
            file: tempfile::tempfile_in(folder.path())?,
            state: Mutex::default(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, bytes: &[u8]) {
        let mut state = self.state();
        let room = (FILE_LIMIT - state.kept).min(bytes.len() as u64) as usize;
        if self.file.write_all_at(&bytes[..room], state.kept).is_ok() {
            state.kept += room as u64;
            state.dropped += (bytes.len() - room) as u64;
        } else {
            state.dropped += bytes.len() as u64;
        }
    }

    pub(crate) fn finish(&self) {
        self.state().done = true;
    }

    /// At most `limit` bytes from `from`, or the last ones. An unfinished
    /// last line waits until it is whole: it could be half a secret.
    pub(crate) fn window(&self, from: Option<u64>, limit: u64) -> Result<Window> {
        let state = *self.state();
        let read = |from: u64, to: u64| -> Result<Vec<u8>> {
            let mut bytes = vec![0; to.saturating_sub(from) as usize];
            self.file.read_exact_at(&mut bytes, from)?;
            Ok(bytes)
        };
        let mut total = state.kept;
        if !state.done && !state.whole {
            let start = total.saturating_sub(MARGIN);
            let tail = read(start, total)?;
            total = tail
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(start, |at| start + at as u64 + 1);
        }
        let from = from.unwrap_or(total.saturating_sub(limit)).min(total);
        let mut to = (from + limit).min(total);
        let before = read(from.saturating_sub(MARGIN), from)?;
        let mut inside = read(from, to)?;
        let mut after = read(to, (to + MARGIN).min(total))?;
        // The next piece starts with a whole character.
        while after.first().is_some_and(|b| b & 0xc0 == 0x80) && inside.len() > 1 {
            after.insert(0, inside.pop().expect("a byte"));
            to -= 1;
        }
        let (before, raw, after) = (text(&before), text(&inside), text(&after));
        let edge = before.len()..before.len() + raw.len();
        let whole = format!("{before}{raw}{after}");
        let mut shown = String::with_capacity(raw.len());
        let mut done = edge.start;
        for (hit, _) in scrub::current().hits(&whole) {
            if hit.end <= done || hit.start >= edge.end {
                continue;
            }
            if hit.start > done || done == edge.start {
                shown.push_str(&whole[done..hit.start.max(done)]);
                shown.push_str(scrub::REDACTED);
            }
            done = hit.end.min(edge.end);
        }
        shown.push_str(&whole[done..edge.end]);
        Ok(Window {
            text: shown,
            raw,
            from,
            to,
            total,
            dropped: state.dropped,
        })
    }
}

/// Lossy, and free of the NUL a transport or PostgreSQL would refuse.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace('\0', "\u{fffd}")
}

/// The fixed command line that starts `run.sh` or `run.ps1`. Both hold only
/// characters every login shell passes on unchanged.
fn line(platform: &str, mark: &str) -> String {
    if platform == "windows" {
        let script: Vec<u8> = WINDOWS
            .replace("MARKER", mark)
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        format!(
            "powershell -NoProfile -NonInteractive -EncodedCommand {}",
            STANDARD.encode(script)
        )
    } else {
        format!("exec /bin/sh -c '{POSIX}' sf {mark}")
    }
}

/// The same for one command given in place, its two outputs kept apart and
/// its exit code passed on (`boxes::run`). It too ends when its input does.
pub(super) fn tied(command: &str) -> String {
    format!(
        "/bin/sh -c '{POSIX}' sf SF-{} {}",
        uuid::Uuid::new_v4().simple(),
        super::boxes::quote(command)
    )
}

/// Splits the machine's output into the host's two marker lines and the rest.
struct Reader<'a> {
    log: &'a Log,
    mark: String,
    held: Vec<u8>,
    started: bool,
    code: Option<i32>,
}

impl Reader<'_> {
    fn push(&mut self, bytes: &[u8]) {
        if self.code.is_some() {
            return;
        }
        self.held.extend_from_slice(bytes);
        if !self.started {
            // Whatever a login script prints first is not the command's.
            let Some(end) = find(&self.held, format!("{} start", self.mark).as_bytes()) else {
                let keep = self.held.len().saturating_sub(self.mark.len() + 8);
                self.held.drain(..keep);
                return;
            };
            let Some(rest) = self.held[end..].iter().position(|b| *b == b'\n') else {
                return;
            };
            self.held.drain(..=end + rest);
            self.started = true;
        }
        let needle = format!("\n{} ", self.mark).into_bytes();
        if let Some(end) = find(&self.held, &needle) {
            let Some(stop) = self.held[end..].iter().position(|b| *b == b'\n') else {
                return;
            };
            self.code = text(&self.held[end..end + stop]).trim().parse().ok();
            self.log.push(&self.held[..end - needle.len()]);
            self.held.clear();
            return;
        }
        // Keep back only what could still turn into the end marker.
        let partial = (1..needle.len())
            .rev()
            .find(|n| self.held.ends_with(&needle[..*n]))
            .unwrap_or(0);
        let ready = self.held.len() - partial;
        self.log.push(&self.held[..ready]);
        self.log.state().whole = partial > 0;
        self.held.drain(..ready);
    }

    fn finish(&mut self) {
        if self.started && self.code.is_none() {
            self.log.push(&self.held);
        }
        self.held.clear();
    }
}

/// The position just after `needle`.
fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|at| at + needle.len())
}

/// Run `script` over `cmd`, an SSH client that only lacks its remote command
/// line. Dropping the future or `stop` ends the command.
pub(crate) async fn run(
    mut cmd: Command,
    platform: &str,
    script: &str,
    log: &Log,
    stop: impl Future<Output = ()>,
) -> Result<End> {
    ensure!(!script.contains('\0'), "NUL in a command");
    let mark = format!("SF-{}", uuid::Uuid::new_v4().simple());
    // OpenSSH joins its arguments with spaces; this is one.
    let mut child = match cmd
        .arg(line(platform, &mark))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            Fault::Client.log(&e.to_string());
            log.finish();
            return Ok(End::NotStarted(Fault::Client));
        }
    };
    let _group = ProcessGroup(child.id().context("missing child PID")? as i32);
    let mut stdin = child.stdin.take().context("no stdin")?;
    let mut stdout = child.stdout.take().context("no stdout")?;
    // The client's own messages name the address and account: for the server
    // log only, and only when the connection never came about.
    let said = tokio::spawn(process::capture(
        child.stderr.take().context("no stderr")?,
        4096,
    ));
    let input = format!("{}\n{mark}\n", script.trim_end_matches('\n'));
    let mut reader = Reader {
        log,
        mark,
        held: Vec::new(),
        started: false,
        code: None,
    };
    let mut quiet = true;
    let work = async {
        let mut sent = false;
        let mut buf = vec![0; 64 * 1024];
        while reader.code.is_none() {
            let n = stdout.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            quiet = false;
            reader.push(&buf[..n]);
            if reader.started && !sent {
                sent = true;
                // Kept open afterwards: closing it ends the command.
                let _ = stdin.write_all(input.as_bytes()).await;
                let _ = stdin.flush().await;
            }
        }
        tokio::time::timeout(DRAIN, child.wait()).await
    };
    let ended = tokio::select! {
        biased;
        () = stop => None,
        status = work => Some(status),
    };
    drop(stdin);
    reader.finish();
    log.finish();
    if !reader.started {
        let Some(Ok(Ok(status))) = ended else {
            return Ok(End::NotStarted(Fault::NoAnswer));
        };
        let said = match tokio::time::timeout(Duration::from_secs(1), said).await {
            Ok(Ok(Ok(said))) => String::from_utf8_lossy(&said.bytes).into_owned(),
            _ => String::new(),
        };
        // PowerShell too ends with 1, which on a test box is Tailscale's.
        let fault = Fault::read(status, quiet && platform != "windows", &said);
        fault.log(&said);
        return Ok(End::NotStarted(fault));
    }
    Ok(match (ended, reader.code) {
        (None, _) => End::Stopped,
        (Some(_), Some(code)) => End::Exited(code),
        (Some(_), None) => End::Lost,
    })
}

#[cfg(test)]
mod tests;
