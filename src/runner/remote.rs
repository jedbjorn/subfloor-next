//! One command on another machine, over an SSH connection the host opens
//! (`dev::Machine::connect`, `boxes::connect`). The command travels on the
//! connection's input once the machine has answered, never in a remote
//! command line. On Windows the command is base64 in `$input`, since PowerShell
//! reads the pipe using the console code page. The host gives it permission to
//! run only after the script confirms receipt. Input stays open while the command
//! runs. On Linux and Mac the script watches for EOF, and on Windows it watches
//! the SSH input handle and, on the desktop, the private pipe to the SSH side.
//!
//! The same holds after a normal end: what a command started ends with it. On
//! Linux its children are known by the `SF_COMMAND` they inherit, even in a
//! session of their own; elsewhere only its process group is. On Windows,
//! the launcher owns a job object for the command's process tree. What a
//! service manager starts is not a child, and stays.
//!
//! Output goes to an unlinked file, so a long build costs no memory and
//! nothing on disk can be read around the scrubber.
use super::{
    client::Fault,
    process::{self, ProcessGroup},
};
use crate::vault::{Secret, detect, scrub};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    fmt::Write as _,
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
    sync::{Mutex as AsyncMutex, MutexGuard as AsyncMutexGuard},
};
use zeroize::Zeroizing;

const POSIX: &str = include_str!("remote/run.sh");
const WINDOWS_START: &str = include_str!("remote/start.ps1");
const WINDOWS: &str = include_str!("remote/run.ps1");
const WINDOWS_AWAKE: &str = include_str!("remote/awake.ps1");
const WINDOWS_COMMAND: &str = include_str!("../../scripts/windows-command.ps1");
const START: Duration = Duration::from_secs(30);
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
    /// The connection never came about, so the command did not run.
    NotStarted(Fault),
    /// Windows never confirmed receipt of the command before the deadline.
    ReadTimeout,
    /// Windows closed the connection before confirming receipt.
    Unread,
    /// The connection ended first: its effect is unknown.
    Lost,
    Stopped,
}

/// What a command printed, standard error included.
pub(crate) struct Log {
    file: File,
    state: Mutex<State>,
    keys: scrub::Needles,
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
    #[cfg(test)]
    pub(crate) fn new() -> Result<Self> {
        Self::with_keys(&[])
    }

    pub(crate) fn with_keys(keys: &[(String, Secret)]) -> Result<Self> {
        let folder = super::scratch::create()?;
        Ok(Self {
            file: tempfile::tempfile_in(folder.path())?,
            state: Mutex::default(),
            keys: scrub::Needles::tagged(keys.iter().map(|(_, key)| (key.expose(), None))),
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

    fn ends_with_newline(&self) -> bool {
        let kept = self.state().kept;
        let mut last = [0];
        kept == 0 || self.file.read_exact_at(&mut last, kept - 1).is_ok() && last[0] == b'\n'
    }

    fn contains_one(&self, needles: &[&[u8]]) -> bool {
        let overlap = needles.iter().map(|n| n.len()).max().unwrap_or(1) - 1;
        let kept = self.state().kept;
        let mut buf = vec![0; 64 * 1024 + overlap];
        for from in (0..kept).step_by(64 * 1024) {
            let size = (kept - from).min(buf.len() as u64) as usize;
            if self.file.read_exact_at(&mut buf[..size], from).is_err() {
                break;
            }
            if needles
                .iter()
                .any(|needle| find(&buf[..size], needle).is_some())
            {
                return true;
            }
        }
        false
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
        for hit in detect::box_ranges(&whole, &self.keys) {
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

/// Keep the Windows line free of shell metacharacters for either OpenSSH
/// default shell. The bootstrap alone fits comfortably through cmd.exe.
fn line(platform: &str, mark: &str) -> String {
    if platform == "windows" {
        powershell(&WINDOWS_START.replace("MARKER", mark))
    } else if platform == "macos" {
        // The script's second argument is reserved for tied commands.
        format!(
            "exec /bin/sh -c {} sf {mark} \"\" macos",
            super::boxes::quote(POSIX)
        )
    } else {
        format!("exec /bin/sh -c {} sf {mark}", super::boxes::quote(POSIX))
    }
}

fn powershell(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!(
        "powershell -NoProfile -NonInteractive -EncodedCommand {}",
        STANDARD.encode(bytes)
    )
}

fn windows_block(input: &mut String, script: &str, end: &str) -> Result<()> {
    for chunk in STANDARD.encode(script).as_bytes().chunks(1000) {
        writeln!(input, "{}", std::str::from_utf8(chunk)?)?;
    }
    writeln!(input, "{end}")?;
    Ok(())
}

/// Run an inline Python script with shell-safe arguments supplied by the caller.
pub(crate) fn python_line(platform: &str, script: &str, args: &[&str]) -> String {
    let python = match platform {
        "windows" => "python",
        "macos" => "PATH=/opt/homebrew/bin:/usr/local/bin:$PATH python3",
        _ => "python3",
    };
    let code = STANDARD.encode(script);
    let mut line = format!(r#"{python} -IS -c "exec(__import__('base64').b64decode('{code}'))""#);
    for arg in args {
        line.push(' ');
        line.push_str(arg);
    }
    line
}

#[cfg(test)]
pub(crate) fn assert_windows_ssh_line(name: &str, line: &str) {
    let len = line.encode_utf16().count();
    println!("{name}: {len}");
    assert!(
        len < 8000,
        "{name} sends {len} characters through Windows SSH"
    );
}

/// Keep the request alive until SSH closes the checkout's input pipe.
pub(crate) fn keep_awake(platform: &str) -> String {
    if platform == "windows" {
        powershell(&format!(
            "{WINDOWS_AWAKE}$q = $input\nwhile ($q.MoveNext()) {{}}"
        ))
    } else {
        r#"exec /bin/sh -c '/usr/bin/caffeinate -i -w "$$" </dev/null >/dev/null 2>&1 & exec /bin/cat >/dev/null'"#.into()
    }
}

/// The same for one command given in place, its two outputs kept apart and
/// its exit code passed on (`boxes::run`). It too ends when its input does.
pub(super) fn tied(command: &str) -> String {
    format!(
        "/bin/sh -c {} sf SF-{} {}",
        super::boxes::quote(POSIX),
        uuid::Uuid::new_v4().simple(),
        super::boxes::quote(command)
    )
}

pub(super) fn log_box_setup(stderr: &process::Capture) {
    for line in stderr.diagnostic().lines() {
        if line.starts_with("Subfloor box setup: ") {
            eprintln!("{}", detect::box_output(line));
        }
    }
}

/// Reads the marker lines and keeps the command's output.
struct Reader<'a> {
    log: &'a Log,
    mark: &'a str,
    held: Vec<u8>,
    code: Option<i32>,
    prepared: bool,
    permission: bool,
    rights: Option<(bool, Vec<String>)>,
}

impl Reader<'_> {
    async fn until_marker(
        &mut self,
        stdout: &mut tokio::process::ChildStdout,
        buf: &mut [u8],
        suffix: &str,
        quiet: &mut bool,
    ) -> bool {
        let needle = format!("{} {suffix}", self.mark);
        loop {
            if let Some(end) = find(&self.held, needle.as_bytes()) {
                if let Some(rest) = self.held[end..].iter().position(|b| *b == b'\n') {
                    let exact = matches!(&self.held[end..end + rest], b"" | b"\r");
                    self.held.drain(..=end + rest);
                    if exact {
                        return true;
                    }
                    continue;
                }
            }
            // The marker can cross reads. Discard earlier login output.
            let keep = self.held.len().saturating_sub(needle.len() + 1);
            self.held.drain(..keep);
            let n = stdout.read(buf).await.unwrap_or(0);
            if n == 0 {
                return false;
            }
            *quiet = false;
            self.held.extend_from_slice(&buf[..n]);
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        if self.code.is_some() {
            return;
        }
        self.held.extend_from_slice(bytes);
        let needle = format!("\n{} ", self.mark).into_bytes();
        while let Some(end) = find(&self.held, &needle) {
            let at = end - needle.len();
            let Some(stop) = self.held[end..].iter().position(|b| *b == b'\n') else {
                self.log.push(&self.held[..at]);
                self.held.drain(..at);
                return;
            };
            let marker = text(&self.held[end..end + stop]);
            match marker.trim() {
                "prepared" => self.prepared = true,
                "permission" => self.permission = true,
                suffix => {
                    if let Some((admin, messages)) = suffix
                        .strip_prefix("rights ")
                        .and_then(|s| s.split_once(' '))
                    {
                        self.rights = STANDARD
                            .decode(messages)
                            .ok()
                            .and_then(|json| serde_json::from_slice(&json).ok())
                            .map(|messages| (admin == "1", messages));
                    } else if let Ok(code) = suffix.parse() {
                        self.code = Some(code);
                    } else {
                        self.log.push(&self.held[..end + stop]);
                        self.held.drain(..end + stop);
                        continue;
                    }
                }
            }
            self.log.push(&self.held[..at]);
            self.held.drain(..=end + stop);
            if self.code.is_some() {
                self.held.clear();
                return;
            }
        }
        // Keep back only what could still turn into a marker.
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
        if self.code.is_none() {
            self.log.push(&self.held);
        }
        self.held.clear();
        let (Some(code), Some((admin, messages))) = (self.code, self.rights.take()) else {
            return;
        };
        if code == 0 {
            return;
        }
        let elevation_required = matches!(code, 740 | 1314);
        let messages: Vec<_> = messages
            .iter()
            .map(|s| s.trim().trim_end_matches(['.', '。']))
            .filter(|s| !s.is_empty())
            .map(str::as_bytes)
            .collect();
        if !elevation_required && !self.permission && !self.log.contains_one(&messages) {
            return;
        }
        let cause = if elevation_required {
            "Windows refused this for lack of administrator rights."
        } else {
            "This command may need Windows administrator rights."
        };
        let advice = if admin {
            "Run this command again with `admin`."
        } else {
            "Ask ADM or DevOps, or have the person run it in an administrator terminal on the box."
        };
        let separator = if self.log.ends_with_newline() {
            ""
        } else {
            "\n"
        };
        self.log
            .push(format!("{separator}{cause} {advice}\n").as_bytes());
    }
}

/// The position just after `needle`.
fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|at| at + needle.len())
}

/// A box probe uses SSH directly. Dropping the future or `stop` ends the command.
pub(crate) async fn run(
    cmd: Command,
    platform: &str,
    script: &str,
    log: &Log,
    keys: &[(String, Secret)],
    stop: impl Future<Output = ()>,
) -> Result<End> {
    run_as(
        cmd,
        platform,
        script,
        log,
        keys,
        stop,
        WindowsCommand {
            admin: true,
            ..Default::default()
        },
    )
    .await
}

#[derive(Default)]
pub(crate) struct WindowsCommand<'a> {
    pub(crate) admin: bool,
    pub(crate) checkout: Option<&'a AsyncMutex<bool>>,
    pub(crate) work: Option<&'a str>,
}

pub(crate) async fn run_as(
    mut cmd: Command,
    platform: &str,
    script: &str,
    log: &Log,
    keys: &[(String, Secret)],
    stop: impl Future<Output = ()>,
    options: WindowsCommand<'_>,
) -> Result<End> {
    ensure!(!script.contains('\0'), "NUL in a command");
    let mark = format!("SF-{}", uuid::Uuid::new_v4().simple());
    let windows = platform == "windows";
    tokio::pin!(stop);
    let mut preparation = None;
    if windows && let Some(checkout) = options.checkout {
        tokio::select! {
            biased;
            () = &mut stop => return Ok(End::Stopped),
            guard = checkout.lock() => if !*guard { preparation = Some(guard); },
        }
    }
    let mut input = Zeroizing::new(String::new());
    if windows {
        let wrapper = if options.admin {
            WINDOWS.replace("$admin = $false # admin option", "$admin = $true")
        } else {
            WINDOWS.to_owned()
        };
        windows_block(&mut input, &wrapper, &format!("{mark} run end"))?;
        windows_block(&mut input, WINDOWS_COMMAND, &format!("{mark} helper end"))?;
        if preparation.is_some() {
            writeln!(&mut *input, "{mark} prepare")?;
        }
        if let Some(work) = options.work {
            writeln!(&mut *input, "{mark} work {work}")?;
        }
    }
    if !keys.is_empty() {
        writeln!(&mut *input, "{mark} keys")?;
        for (name, value) in keys {
            let encoded = Zeroizing::new(STANDARD.encode(value.expose()));
            writeln!(&mut *input, "{name} {encoded}", encoded = encoded.as_str())?;
        }
        writeln!(&mut *input, "{mark} keys end")?;
    }
    if windows {
        let encoded = Zeroizing::new(STANDARD.encode(script));
        for line in encoded.as_bytes().chunks(1000) {
            writeln!(&mut *input, "{}", std::str::from_utf8(line)?)?;
        }
        writeln!(&mut *input, "{mark}")?;
    } else {
        writeln!(&mut *input, "{}\n{mark}", script.trim_end_matches('\n'))?;
    }
    // OpenSSH joins its arguments with spaces. The remote line is one argument.
    cmd.arg(line(platform, &mark))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let end = async {
        let first = attempt(
            &mut cmd,
            windows,
            &mark,
            &input,
            log,
            stop.as_mut(),
            &mut preparation,
        )
        .await?;
        // Until the host sees the read marker it never sends "go", so the
        // first script cannot have started the command, even if its reply was lost.
        if windows
            && matches!(
                first,
                End::ReadTimeout | End::Unread | End::NotStarted(Fault::NoAnswer)
            )
        {
            return attempt(
                &mut cmd,
                windows,
                &mark,
                &input,
                log,
                stop.as_mut(),
                &mut preparation,
            )
            .await;
        }
        Ok(first)
    }
    .await;
    log.finish();
    end
}

async fn attempt(
    cmd: &mut Command,
    windows: bool,
    mark: &str,
    input: &str,
    log: &Log,
    stop: impl Future<Output = ()>,
    preparation: &mut Option<AsyncMutexGuard<'_, bool>>,
) -> Result<End> {
    tokio::pin!(stop);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            Fault::Client.log(&e.to_string());
            return Ok(End::NotStarted(Fault::Client));
        }
    };
    let group = ProcessGroup(child.id().context("missing child PID")? as i32);
    let mut stdin = child.stdin.take().context("no stdin")?;
    let mut stdout = child.stdout.take().context("no stdout")?;
    // The client's own messages name the address and account. They go to the server log.
    let stderr = child.stderr.take().context("no stderr")?;
    let said = tokio::spawn(async move {
        let captured = process::capture(stderr, 4096).await?;
        if windows {
            log_box_setup(&captured);
        }
        Ok::<_, anyhow::Error>(captured)
    });
    let mut reader = Reader {
        log,
        mark,
        held: Vec::new(),
        code: None,
        prepared: false,
        permission: false,
        rights: None,
    };
    let mut buf = vec![0; 64 * 1024];
    let mut quiet = true;
    let mut started = false;
    let start = async {
        started = reader
            .until_marker(&mut stdout, &mut buf, "start", &mut quiet)
            .await;
        if !started {
            return false;
        }
        let sent = stdin.write_all(input.as_bytes()).await;
        let _ = stdin.flush().await;
        !windows
            || (sent.is_ok()
                && reader
                    .until_marker(&mut stdout, &mut buf, "read", &mut quiet)
                    .await)
    };
    let ready = tokio::select! {
        biased;
        () = &mut stop => return Ok(End::Stopped),
        ready = async {
            if windows {
                tokio::time::timeout(START, start).await
            } else {
                Ok(start.await)
            }
        } => match ready {
            Ok(ready) => ready,
            Err(_) => return Ok(End::ReadTimeout),
        },
    };
    if !ready {
        drop(stdin);
        let status = tokio::time::timeout(DRAIN, child.wait()).await;
        let said = match tokio::time::timeout(Duration::from_secs(1), said).await {
            Ok(Ok(Ok(said))) => String::from_utf8_lossy(&said.bytes).into_owned(),
            _ => String::new(),
        };
        let fault = match status {
            // PowerShell too ends with 1, which on a test box is Tailscale's.
            Ok(Ok(status)) => Fault::read(status, quiet && !windows, &said),
            _ => Fault::NoAnswer,
        };
        fault.log(&said);
        return Ok(if started {
            End::Unread
        } else {
            End::NotStarted(fault)
        });
    }
    let work = async {
        if windows
            && stdin
                .write_all(format!("{mark} go\n").as_bytes())
                .await
                .is_err()
        {
            return End::Lost;
        }
        // Keep stdin open while the command runs.
        reader.push(&[]);
        while reader.code.is_none() {
            if reader.prepared
                && let Some(mut guard) = preparation.take()
            {
                *guard = true;
            }
            let n = stdout.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            reader.push(&buf[..n]);
        }
        if !windows || reader.code.is_none() {
            let _ = tokio::time::timeout(DRAIN, child.wait()).await;
        }
        reader.code.map_or(End::Lost, End::Exited)
    };
    let end = tokio::select! {
        biased;
        () = &mut stop => End::Stopped,
        end = work => end,
    };
    if reader.prepared
        && let Some(mut guard) = preparation.take()
    {
        *guard = true;
    }
    reader.finish();
    if windows && matches!(end, End::Exited(_)) {
        // PowerShell waits for EOF before exiting. Keep SSH attached for cleanup.
        drop(stdin);
        tokio::spawn(async move {
            let _group = group;
            let _ = tokio::time::timeout(DRAIN, async {
                let _ = tokio::io::copy(&mut stdout, &mut tokio::io::sink()).await;
                child.wait().await
            })
            .await;
        });
    }
    Ok(end)
}

#[cfg(test)]
mod tests;
