//! All child processes share a cancellation boundary and a small environment.

use anyhow::{Context, Result, ensure};
use std::os::unix::fs::DirBuilderExt;
use std::{
    collections::VecDeque,
    env,
    future::Future,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdout, Command},
};

// Both providers can emit very large tool events. Drain an oversized line
// in bounded chunks and discard it. Never return partial JSON to an adapter.
pub(super) struct Events<R> {
    reader: BufReader<R>,
    line: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Events<R> {
    pub fn new(pipe: R) -> Self {
        Self {
            reader: BufReader::new(pipe),
            line: Vec::new(),
        }
    }

    pub async fn next(&mut self) -> Result<Option<serde_json::Value>> {
        // OpenCode repeats a picture it was given, in base64 on one line.
        const LIMIT: u64 = 16 * 1024 * 1024;
        loop {
            self.line.clear();
            let size = (&mut self.reader)
                .take(LIMIT)
                .read_until(b'\n', &mut self.line)
                .await?;
            if size == 0 {
                return Ok(None);
            }
            if size as u64 == LIMIT && !self.line.ends_with(b"\n") {
                while !self.line.ends_with(b"\n") {
                    self.line.clear();
                    if (&mut self.reader)
                        .take(LIMIT)
                        .read_until(b'\n', &mut self.line)
                        .await?
                        == 0
                    {
                        break;
                    }
                }
                return Ok(Some(serde_json::Value::Null));
            }
            if !self.line.iter().all(u8::is_ascii_whitespace) {
                return Ok(Some(
                    serde_json::from_slice(&self.line)
                        .context("Provider emitted an invalid JSON event")?,
                ));
            }
        }
    }
}

pub(crate) use super::scratch::{RELEASES, create as scratch, release as release_scratch};

// Providers use their existing CLI login. Never forward DB, API key or
// deployment environment variables, or an SSH agent, to either installation.
pub(crate) fn provider(
    executable: &Path,
    cwd: &Path,
    config_dir: &str,
    profile: Option<&Path>,
) -> Result<Command> {
    let mut cmd = command(executable, cwd);
    if let Some(home) = profile {
        cmd.env("HOME", home)
            .env("CODEX_HOME", home.join(".codex"))
            .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_STATE_HOME", home.join(".local/state"));
    } else {
        for key in ["HOME", config_dir] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
    }
    if let Some(path) = env::var_os("PATH") {
        let paths = env::split_paths(&path).filter(|p| p.is_absolute());
        cmd.env("PATH", env::join_paths(paths)?);
    }
    Ok(cmd)
}

/// A model-driven harness CLI: `provider`, started inside the credential
/// mask (`confine`), with no way to use SSH itself. The caller appends the
/// CLI's own arguments. `ask` is the read-only host of an investigating turn.
pub(crate) fn harness(
    executable: &Path,
    cwd: &Path,
    config_dir: &str,
    profile: Option<&Path>,
    ask: Option<&super::confine::ReadOnly>,
    tests: Option<&Path>,
) -> Result<Command> {
    let mut cmd = provider(Path::new(super::confine::BWRAP), cwd, config_dir, profile)?;
    cmd.args(super::confine::wrap(
        cwd,
        profile,
        ask,
        [
            super::confine::cli_sign_ins(config_dir, profile),
            super::confine::native(config_dir, profile),
        ]
        .concat(),
        tests,
    ))
    .arg(executable);
    super::confine::no_ssh(&mut cmd);
    if let Some(tests) = tests {
        cmd.env(crate::test_files::VARIABLE, tests);
    }
    Ok(cmd)
}

/// Inside a harness's data: what steers its later sessions.
const SETTINGS: &[&str] = &[
    "settings.json",
    "settings.local.json",
    "CLAUDE.md",
    "agents",
    "commands",
    "hooks",
    "output-styles",
    "plugins",
    "rules",
    "skills",
    "config.toml",
    "AGENTS.md",
    "AGENTS.override.md",
    "hooks.json",
    "prompts",
];

/// The read-only host of one Ask turn, review or closing turn, or None for
/// editing work and the turns without a shell, which have their own confinement.
pub(super) fn ask_view(
    job: &super::Job,
    cwd: &Path,
    config_dir: &str,
    scratch: &[&Path],
) -> Result<Option<super::confine::ReadOnly>> {
    if !job.investigates() && !job.closing {
        return Ok(None);
    }
    let program = if config_dir == "CODEX_HOME" {
        &job.codex
    } else {
        &job.claude
    };
    let mut view = read_only(job, cwd, &[program]);
    let folder = if config_dir == "CODEX_HOME" {
        ".codex"
    } else {
        ".claude"
    };
    let data = if let Some(home) = &job.profile {
        view.writable.push(home.clone());
        Some(home.join(folder))
    } else {
        let home = env::var_os("HOME").map(std::path::PathBuf::from);
        let named = env::var_os(config_dir).map(std::path::PathBuf::from);
        // Without its own folder, Claude Code keeps a state file in the home,
        // shared with the person's other sessions: this turn gets a copy.
        if let (None, ".claude", Some(file), Some(dir)) = (
            &named,
            folder,
            home.as_ref().map(|h| h.join(".claude.json")),
            scratch.first(),
        ) && file.is_file()
        {
            let copy = dir.join("claude.json");
            std::fs::copy(&file, &copy)?;
            view.copies.push((copy, file));
        }
        named.or_else(|| home.map(|h| h.join(folder)))
    };
    if let Some(data) = data {
        // What the mask hides must not come back over it.
        let hidden = super::confine::native(config_dir, job.profile.as_deref());
        view.fixed = SETTINGS
            .iter()
            .map(|name| data.join(name))
            .filter(|path| !hidden.contains(path))
            .collect();
        view.writable.push(data);
    }
    view.writable
        .extend(scratch.iter().map(|p| (*p).to_owned()));
    hand_out(job, &mut view);
    if job.kind == "review" {
        view.writable.push(cwd.to_owned());
        view.fixed.extend(supplied(cwd)?);
    }
    Ok(Some(view))
}

/// The read-only host with this job's folders and `programs` in sight.
pub(super) fn read_only(
    job: &super::Job,
    cwd: &Path,
    programs: &[&Path],
) -> super::confine::ReadOnly {
    super::confine::ReadOnly {
        keep: super::scratch::state()
            .into_iter()
            .chain([cwd, job.repo.as_path()])
            .chain(programs.iter().copied())
            .chain((!job.worktree.as_os_str().is_empty()).then_some(job.worktree.as_path()))
            .map(Path::to_owned)
            .collect(),
        ..Default::default()
    }
}

/// Show an Ask without a checkout what the host puts there for it.
pub(super) fn hand_out(job: &super::Job, view: &mut super::confine::ReadOnly) {
    view.aside = aside(job).and_then(|tree| crate::outputs::shelf(&tree));
    if let Some(grant) = job.records.as_ref().filter(|g| g.bench.older()) {
        older(job, grant.bench.folders(), view);
    }
}

/// Let a turn from before `sc output publish` and `sc benchmark save` write
/// the folders it was told about. Goes with `outputs::older`.
fn older(job: &super::Job, results: Vec<PathBuf>, view: &mut super::confine::ReadOnly) {
    let outputs = |tree: &Path| {
        let files = job.full.as_ref().filter(|_| job.kind == "ask")?;
        crate::outputs::prepare(tree, files.run)
    };
    match aside(job) {
        Some(tree) => {
            let results = results.into_iter();
            view.copies
                .extend(results.map(|f| (f, crate::benchmarks::ASIDE.into())));
            view.copies.extend(outputs(&tree).and_then(|folder| {
                let at = Path::new(crate::full::ASIDE).join(folder.file_name()?);
                Some((folder, at))
            }));
        }
        None => {
            view.writable.extend(results);
            view.writable.extend(outputs(&job.worktree));
        }
    }
}

/// The private folder that stands in for the checkout of an Ask in the
/// project's own folder, before its chat has a worktree.
pub(super) fn aside(job: &super::Job) -> Option<PathBuf> {
    let files = job.full.as_ref().filter(|_| job.kind == "ask")?;
    if job.worktree.exists() {
        return None;
    }
    let folder = crate::outputs::aside(files.chat)?;
    let made = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder);
    made.ok().map(|()| folder)
}

/// What the host put in a review's folder to judge: all but its work copy,
/// and the benchmarks folder of one from before `sc benchmark save`.
pub(super) fn supplied(cwd: &Path) -> Result<Vec<std::path::PathBuf>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(cwd)? {
        let entry = entry?;
        let name = entry.file_name();
        if name != super::WORK
            && name != crate::benchmarks::FOLDER
            && name != crate::benchmarks::OTHER
        {
            found.push(entry.path());
        }
    }
    Ok(found)
}

/// Download and build caches the usual tools must be able to write. On a
/// read-only host they go with the turn's scratch.
pub(super) fn caches(cmd: &mut Command, scratch: &Path) {
    for (key, name) in [
        ("GOCACHE", "go-build"),
        ("UV_CACHE_DIR", "uv"),
        ("YARN_CACHE_FOLDER", "yarn"),
        ("npm_config_cache", "npm"),
    ] {
        cmd.env(key, scratch.join(name));
    }
}

/// The disk a command that names no folder of its own writes to.
static STATE: OnceLock<PathBuf> = OnceLock::new();

pub fn configure_disk(state: &Path) {
    let _ = STATE.set(state.to_owned());
}

/// The server's state directory, once the server has set it.
pub(crate) fn state() -> Option<&'static Path> {
    STATE.get().map(PathBuf::as_path)
}

/// The largest file a command may write: what the disk has free, less a
/// gigabyte the server and its database need to go on.
pub(crate) fn file_room(cwd: &Path) -> libc::rlim_t {
    const KEEP: u64 = 1 << 30;
    const LEAST: u64 = 64 << 20;
    let folder = match STATE.get() {
        Some(state) if cwd == Path::new("/") => state,
        _ => cwd,
    };
    crate::outputs::free_space(folder).map_or(libc::RLIM_INFINITY, |free| {
        free.saturating_sub(KEEP).max(LEAST)
    })
}

pub(crate) fn command(executable: &Path, cwd: &Path) -> Command {
    let file_limit = file_room(cwd);
    let mut cmd = Command::new(executable);
    cmd.current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("NO_COLOR", "1")
        .process_group(0)
        .kill_on_drop(true);
    // SAFETY: the post-fork function uses only Linux syscalls, with no locks or allocations.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            limit(libc::RLIMIT_CORE, 0)?;
            limit(libc::RLIMIT_FSIZE, file_limit)
        });
    }
    cmd
}

// Only run in pre_exec. Never raise a stricter limit inherited from the host.
fn limit(resource: libc::__rlimit_resource_t, maximum: libc::rlim_t) -> std::io::Result<()> {
    let mut bounds = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: both syscalls receive a pointer to a live local rlimit value.
    unsafe {
        if libc::getrlimit(resource, &mut bounds) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        bounds.rlim_max = bounds.rlim_max.min(maximum);
        bounds.rlim_cur = bounds.rlim_cur.min(bounds.rlim_max);
        if libc::setrlimit(resource, &bounds) != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// A reader of files strangers wrote.
pub(crate) fn reader_limits(cmd: &mut Command) {
    // SAFETY: the post-fork function uses only getrlimit/setrlimit syscalls.
    unsafe {
        cmd.pre_exec(|| {
            limit(libc::RLIMIT_AS, 1024 * 1024 * 1024)?;
            limit(libc::RLIMIT_CPU, 15)
        });
    }
}

/// Git reading or packing a project's objects for the host.
pub(crate) fn push_limits(cmd: &mut Command) {
    git_limits(cmd, PROCESSOR);
}

/// Seconds of processor time for such a step.
pub(crate) const PROCESSOR: u64 = 300;

pub(crate) fn git_limits(cmd: &mut Command, processor: u64) {
    // SAFETY: the post-fork function uses only getrlimit/setrlimit syscalls.
    unsafe {
        cmd.pre_exec(move || {
            limit(libc::RLIMIT_AS, 2048 * 1024 * 1024)?;
            limit(libc::RLIMIT_CPU, processor)
        });
    }
}

/// The processes one step of a run started, for how busy they are.
#[derive(Clone, Default)]
pub(super) struct Started(Arc<Mutex<Vec<u32>>>);

tokio::task_local! {
    pub(super) static STARTED: Started;
}

impl Started {
    /// The processor time they used so far.
    pub async fn processor(&self) -> Duration {
        let roots = self.0.lock().expect("started processes").clone();
        tokio::task::spawn_blocking(move || crate::scheduler::memory::processor(&roots))
            .await
            .unwrap_or_default()
    }
}

/// The group of a child just started, noted for the step that started it.
fn group(child: &tokio::process::Child) -> Result<ProcessGroup> {
    let pid = child.id().context("missing child PID")?;
    let _ = STARTED.try_with(|s| s.0.lock().expect("started processes").push(pid));
    Ok(ProcessGroup(pid as i32))
}

/// The harness ended by itself before its turn did.
#[derive(Debug)]
pub(crate) struct Died(&'static str);

impl std::fmt::Display for Died {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Died {}

// kill_on_drop covers only the direct child. Close any remaining members of
// its process group on cancellation, timeout, I/O failure and normal exit.
pub(crate) struct ProcessGroup(pub(crate) i32);
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        // SAFETY: the child is started in its own group with PGID = child PID.
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }
}

pub(crate) struct Capture {
    pub bytes: Vec<u8>,
    pub truncated: bool,
    tail: Vec<u8>,
}

impl Capture {
    pub fn display(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.bytes).into_owned();
        if self.truncated {
            text.push_str("\n[output truncated]");
        }
        text
    }

    pub fn diagnostic(&self) -> String {
        if self.truncated {
            format!("[output truncated]\n{}", String::from_utf8_lossy(&self.tail))
        } else {
            self.display()
        }
    }
}

// Continue draining after the cap. A full pipe must never stall the child.
pub(crate) async fn capture(mut reader: impl AsyncRead + Unpin, limit: usize) -> Result<Capture> {
    let mut bytes = Vec::new();
    let mut buf = vec![0; 8192];
    let mut truncated = false;
    let mut tail = Vec::new();
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let keep = n.min(limit - bytes.len());
        bytes.extend_from_slice(&buf[..keep]);
        truncated |= keep < n;
        if truncated {
            tail.extend_from_slice(&buf[..n]);
            if tail.len() > 4096 {
                tail.drain(..tail.len() - 4096);
            }
        }
    }
    Ok(Capture { bytes, truncated, tail })
}

pub(crate) async fn execute<T, F: Future<Output = Result<T>>>(
    cmd: &mut Command,
    input: &[u8],
    read: impl FnOnce(ChildStdout) -> F,
) -> Result<(ExitStatus, T, Capture)> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let group = group(&child)?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let send = async move {
        let result = stdin.write_all(input).await;
        drop(stdin);
        Ok::<_, anyhow::Error>(result)
    };
    let wait = async move {
        let status = child.wait().await?;
        drop(group);
        Ok::<_, anyhow::Error>(status)
    };
    let (sent, out, err, status) =
        tokio::try_join!(send, read(stdout), capture(stderr, 16 * 1024), wait,)?;
    if status.success() {
        sent.context("the command closed its input before receiving the assignment")?;
    }
    Ok((status, out, err))
}

/// Run a command whose output and errors arrive on one pipe, in the order it
/// wrote them, and hand over each piece as it comes.
pub(crate) async fn follow(
    cmd: &mut Command,
    input: &[u8],
    mut each: impl FnMut(&[u8]) -> Result<()> + Send,
) -> Result<ExitStatus> {
    let (reader, writer) = std::io::pipe()?;
    let mut reader =
        tokio::net::unix::pipe::Receiver::from_owned_fd(std::os::fd::OwnedFd::from(reader))?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .spawn()?;
    // The pipe ends when the command's own ends of it close.
    cmd.stdout(Stdio::null()).stderr(Stdio::null());
    let group = group(&child)?;
    let mut stdin = child.stdin.take().unwrap();
    let send = async move {
        // A command that ends early need not read all of its input.
        let _ = stdin.write_all(input).await;
        Ok::<_, anyhow::Error>(())
    };
    let read = async {
        let mut buf = vec![0; 64 * 1024];
        loop {
            match reader.read(&mut buf).await? {
                0 => return Ok::<_, anyhow::Error>(()),
                n => each(&buf[..n])?,
            }
        }
    };
    let wait = async move {
        let status = child.wait().await?;
        drop(group);
        Ok::<_, anyhow::Error>(status)
    };
    let ((), (), status) = tokio::try_join!(send, read, wait)?;
    Ok(status)
}

/// A header line, then exactly the given bytes of each file in order, on
/// the command's input. Reports whether all of it was accepted: a runner
/// that answers busy closes its input without reading the files.
pub(crate) async fn stream(
    cmd: &mut Command,
    header: Vec<u8>,
    files: &[(std::path::PathBuf, u64)],
    limit: usize,
) -> Result<(ExitStatus, Capture, bool)> {
    let (status, output, _, sent) = stream_with_errors(cmd, header, files, limit).await?;
    Ok((status, output, sent))
}

pub(crate) async fn stream_with_errors(
    cmd: &mut Command,
    header: Vec<u8>,
    files: &[(std::path::PathBuf, u64)],
    limit: usize,
) -> Result<(ExitStatus, Capture, Capture, bool)> {
    let files = files.to_vec();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let group = group(&child)?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let send = async move {
        let sent = async {
            stdin.write_all(&header).await?;
            // One open at a time: a first send can be thousands of files.
            for (file, size) in files {
                let source = tokio::fs::File::open(file).await?;
                let mut body = tokio::io::AsyncReadExt::take(source, size);
                if tokio::io::copy(&mut body, &mut stdin).await? != size {
                    return Ok(false);
                }
            }
            stdin.shutdown().await?;
            Ok::<_, std::io::Error>(true)
        }
        .await;
        drop(stdin);
        Ok::<_, anyhow::Error>(sent.unwrap_or(false))
    };
    let wait = async move {
        let status = child.wait().await?;
        drop(group);
        Ok::<_, anyhow::Error>(status)
    };
    let (sent, out, errors, status) = tokio::try_join!(
        send,
        capture(stdout, limit),
        capture(stderr, 16 * 1024),
        wait
    )?;
    Ok((status, out, errors, sent))
}

/// Short machine-readable replies and patches have to be complete and lossless.
pub(crate) async fn output(cmd: &mut Command, limit: usize) -> Result<String> {
    let (status, out, _) = execute(cmd, &[], |pipe| capture(pipe, limit)).await?;
    ensure!(status.success(), "process exited with {status}");
    ensure!(!out.truncated, "output exceeds {limit} bytes");
    String::from_utf8(out.bytes).context("output is not UTF-8")
}

/// A single model session with full-duplex JSONL. Read frames independently
/// of the steering channel. Cancelling a select branch must never discard
/// the first half of a provider event or leave its output pipe blocked.
pub(super) struct Interactive {
    child: tokio::process::Child,
    _group: ProcessGroup,
    input: Option<tokio::process::ChildStdin>,
    frames: tokio::sync::mpsc::Receiver<Result<serde_json::Value>>,
    reader: tokio::task::JoinHandle<()>,
    errors: tokio::task::JoinHandle<()>,
    trail: Arc<Mutex<Trail>>,
    started: Instant,
    logged: bool,
}

/// What explains an exit in the server's log: the kinds of the last events
/// and the end of stderr. Never an event's content.
#[derive(Default)]
struct Trail {
    events: usize,
    kinds: VecDeque<String>,
    stderr: VecDeque<u8>,
    /// What it wrote stays out of the log (`Interactive::discreet`).
    discreet: bool,
}

/// Bytes of stderr kept for the log.
const STDERR: usize = 2048;

impl Trail {
    fn event(&mut self, event: &serde_json::Value) {
        self.events += 1;
        // Names only, in the plain form both providers use for them.
        let name = |v: &serde_json::Value| {
            v.as_str()
                .filter(|s| s.len() <= 48)
                .filter(|s| {
                    s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_/-".contains(&b))
                })
                .map(str::to_owned)
        };
        let kind = name(&event["type"]).or_else(|| name(&event["method"]));
        let kind = match (kind, name(&event["subtype"])) {
            (Some(kind), Some(sub)) => format!("{kind}/{sub}"),
            (Some(kind), None) => kind,
            _ => "other".into(),
        };
        if self.kinds.len() == 4 {
            self.kinds.pop_front();
        }
        self.kinds.push_back(kind);
    }

    fn describe(&mut self) -> String {
        let kinds = Vec::from(self.kinds.clone()).join(", ");
        let raw = String::from_utf8_lossy(self.stderr.make_contiguous()).into_owned();
        let stderr = crate::vault::scrub::scrub_owned(raw);
        let stderr = match env::var("HOME") {
            Ok(home) if home.len() > 1 => stderr.replace(&home, "~"),
            _ => stderr,
        };
        let stderr = if self.discreet {
            "its own words are not logged".into()
        } else if stderr.trim().is_empty() {
            "nothing on stderr".into()
        } else {
            format!("stderr: {}", crate::labels::single_line(&stderr))
        };
        format!("{} events ({kinds}); {stderr}", self.events)
    }
}

impl Interactive {
    /// Keep what the harness itself writes out of the log: it may quote what
    /// it read.
    pub(super) fn discreet(&self) {
        self.trail.lock().expect("provider trail").discreet = true;
    }

    pub fn spawn(cmd: &mut Command) -> Result<Self> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let group = group(&child)?;
        let input = child.stdin.take();
        let pipe = child.stdout.take().context("missing provider output")?;
        let mut noise = child.stderr.take().context("missing provider errors")?;
        let trail = Arc::new(Mutex::new(Trail::default()));
        let seen = trail.clone();
        let errors = tokio::spawn(async move {
            let mut buf = [0; 4096];
            while let Ok(n @ 1..) = noise.read(&mut buf).await {
                let kept = &mut seen.lock().expect("provider trail").stderr;
                kept.extend(&buf[..n]);
                let over = kept.len().saturating_sub(STDERR);
                kept.drain(..over);
            }
        });
        let (output, frames) = tokio::sync::mpsc::channel(16);
        let seen = trail.clone();
        let reader = tokio::spawn(async move {
            let mut reader = Events::new(pipe);
            while let Some(event) = reader.next().await.transpose() {
                if let Ok(event) = &event {
                    seen.lock().expect("provider trail").event(event);
                }
                let failed = event.is_err();
                if output.send(event).await.is_err() || failed {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            _group: group,
            input,
            frames,
            reader,
            errors,
            trail,
            started: Instant::now(),
            logged: false,
        })
    }
    /// The process started for this harness: the sandbox around it.
    pub(super) fn id(&self) -> Option<u32> {
        self.child.id()
    }
    pub async fn send(&mut self, data: &serde_json::Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(data)?;
        bytes.push(b'\n');
        self.input
            .as_mut()
            .context("Provider input closed")?
            .write_all(&bytes)
            .await?;
        Ok(())
    }
    /// The next event. No clock: a long command shows nothing for hours.
    /// What ends the wait is the end of the process, even when something it
    /// started still holds its output open.
    pub async fn recv(&mut self) -> Result<serde_json::Value> {
        let frame = tokio::select! {
            biased;
            frame = self.frames.recv() => frame,
            // What it wrote last may still be on its way.
            _ = self.child.wait() => {
                tokio::time::timeout(Duration::from_secs(5), self.frames.recv())
                    .await
                    .unwrap_or(None)
            }
        };
        if let Some(frame) = frame {
            return frame;
        }
        // Its output is closed. The exit says why, for the server's log.
        let exit = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
        self.log(exit.ok().and_then(|e| e.ok())).await;
        anyhow::bail!(Died("The harness closed before completing the response"))
    }
    /// One line in the server's log about a process that ended badly. The
    /// person sees a fixed message: provider text can hold what it read.
    async fn log(&mut self, exit: Option<ExitStatus>) {
        if std::mem::replace(&mut self.logged, true) {
            return;
        }
        let _ = tokio::time::timeout(Duration::from_millis(200), &mut self.errors).await;
        let exit = exit.map_or("still running with its output closed".into(), |e| {
            e.to_string()
        });
        let trail = self.trail.lock().expect("provider trail").describe();
        let after = self.started.elapsed().as_secs_f32();
        eprintln!("Harness ended after {after:.1} s: {exit}; {trail}");
    }
    /// Close the session after its final answer, and say whether that went
    /// well. The answer stands either way; the server's log has the cause.
    pub async fn finish(mut self) -> bool {
        let exit = self.stop().await.ok();
        let clean = exit.is_some_and(|status| status.success());
        if !clean {
            self.log(exit).await;
        }
        clean
    }
    /// Close input and wait for the exit without judging its status. Only for
    /// adapters that know already how the turn ended.
    pub async fn close(mut self) -> Result<ExitStatus> {
        self.stop().await
    }
    async fn stop(&mut self) -> Result<ExitStatus> {
        self.input.take();
        // Keep draining shutdown notifications in case the harness emits
        // more than one channel's worth before flushing the transcript.
        let stop = async {
            loop {
                tokio::select! {
                    status=self.child.wait()=>return status,
                    data=self.frames.recv()=>if data.is_none() {return self.child.wait().await},
                }
            }
        };
        Ok(tokio::time::timeout(Duration::from_secs(8), stop)
            .await
            .context("Provider did not finish closing the session")??)
    }
}
impl Drop for Interactive {
    fn drop(&mut self) {
        self.reader.abort();
        self.errors.abort();
    }
}
