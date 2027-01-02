//! Linux local runner for a trusted operator and trusted repositories.
//!
//! CLI compatibility checked against Codex 0.178.0 (app-server) and
//! Claude Code 2.1.353 (stream-json). Tests use a real child
//! process, Git worktrees and local Bubblewrap, without a model call.
//! Codex authenticates via the operator's login and uses its native sandbox.
//! The CLI may still read host files as the runtime user. Run the daemon
//! under a dedicated account without production access.

pub(crate) mod acceptance;
mod approval;
pub(crate) mod baseline;
pub(crate) mod bot_pr;
pub(crate) mod boxes;
pub(crate) mod branch;
pub(crate) mod bundle;
pub(crate) mod checks;
mod claude;
pub(crate) use claude::REQUIRED as CLAUDE_REQUIRED;
pub(crate) mod client;
mod codex;
pub(crate) mod confine;
pub(crate) mod context;
pub(crate) mod dev;
mod documentation;
pub(crate) mod drive;
pub(crate) mod follow;
pub(crate) mod git;
pub(crate) mod keep;
pub(crate) mod kept;
mod lead_tools;
#[cfg(test)]
pub(crate) use lead_tools::tests::job as test_job;
pub(crate) mod limits;
pub(crate) mod opencode;
mod pack;
pub(crate) mod process;
pub(crate) mod release;
pub(crate) mod remote;
pub(crate) mod reuse;
mod scratch;
mod taps;
pub(crate) use taps::Calls;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
pub(crate) use scratch::{recover, state};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::timeout,
};
use uuid::Uuid;

use crate::vault::{
    detect::{self, At, Direction},
    scrub::{self, scrub},
};

#[derive(Clone)]
pub struct Job {
    pub(crate) step: Option<Uuid>,
    /// The hidden turn that writes where a chat stopped (`crate::position`):
    /// the chat's own session and tools, so it reads the prompt cache, but
    /// it may only run `sc position`, the host is read-only and the harness
    /// saves nothing.
    pub closing: bool,
    pub bot_pr: bool,
    pub(crate) maintenance: bool,
    pub mixed: Option<crate::helpers::Grant>,
    pub inbox: Option<crate::steering::Inbox>,
    pub background: Option<crate::background::Agent>,
    /// What this turn marks with `sc` (marks.rs).
    pub marks: Option<crate::marks::Grant>,
    pub profile: Option<PathBuf>,
    pub repo: PathBuf,
    pub worktree: PathBuf,
    pub kind: String,
    pub prompt: String,
    pub verify: Option<String>,
    pub named_checks: Option<checks::Binding>,
    pub remote: Option<dev::Remote>,
    pub packs: Vec<String>,
    pub provider: String,
    pub session: Option<Uuid>,
    pub codex: PathBuf,
    pub claude: PathBuf,
    pub opencode: Option<opencode::Launch>,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The clock of the two kinds that have one: a helper's question and a
    /// research run. Everything else ends when its process does, or when a
    /// person cancels it.
    pub timeout: Option<Duration>,
    /// Set exactly for `kind == "research"`: the web the research agent may
    /// use and what the host observes it doing.
    pub research: Option<std::sync::Arc<crate::research::child::Child>>,
    /// The research tools for an eligible lead; `research::tool::offered`
    /// decides per turn.
    pub lead_research: Option<crate::research::tool::Grant>,
    /// The project records tools for a project turn; `records::offered`
    /// decides per turn.
    pub records: Option<crate::records::Grant>,
    /// The project's other machines; `broker::offered` decides per
    /// turn.
    pub machines: Option<crate::environments::broker::Grant>,
    /// The verification of finished work: a step that only reads the
    /// candidate, and may use the project's machines.
    pub verifying: bool,
    /// The owner's own browser, in their chats.
    pub browser: Option<crate::operator_browser::Grant>,
    /// Questions to the person; `questions::offered` decides per turn.
    pub questions: Option<crate::questions::Grant>,
    /// Command access (commands.rs) for every turn with a shell.
    pub commands: crate::commands::Mode,
    /// Linked specs and decisions too large for the prompt, for a review's
    /// scope/ folder (planning/scope.rs).
    pub scope: Vec<(String, String)>,
    /// Where this chat's long texts are kept for its agents.
    pub full: Option<crate::full::Files>,
    /// Pictures beside the prompt, in base64.
    pub pictures: Vec<String>,
    /// The project's absolute rules, for PLN, DEV and REV (rules.rs).
    pub rules: Option<crate::rules::Rules>,
    /// Who its own Git commits are by, as `Name <address>` (attribution.rs).
    pub author: Option<String>,
    /// The project's test files (test_files.rs).
    pub test_files: Option<crate::test_files::Turn>,
    /// A model used as a function: its whole answer is JSON of this schema.
    /// Codex and Claude Code hold it to that. OpenCode has no way to, so it
    /// gets no such work (`research::lead::formed`).
    pub schema: Option<serde_json::Value>,
}

impl Job {
    /// A model run with a prompt and nothing else: no checkout, no tools, no
    /// session. Whoever builds one names what it has (`..Job::bare(…)`), so a
    /// new field is off everywhere until somebody turns it on. `cli`: where
    /// Codex and Claude Code are.
    pub(crate) fn bare(
        cli: (&Path, &Path),
        kind: &str,
        lead: &crate::models::Lead,
        prompt: String,
    ) -> Self {
        Self {
            step: None,
            kind: kind.into(),
            prompt,
            provider: lead.provider.clone(),
            model: lead.model.clone(),
            effort: lead.effort.clone(),
            codex: cli.0.into(),
            claude: cli.1.into(),
            closing: false,
            bot_pr: false,
            maintenance: false,
            mixed: None,
            inbox: None,
            background: None,
            marks: None,
            profile: None,
            repo: Default::default(),
            worktree: Default::default(),
            verify: None,
            named_checks: None,
            remote: None,
            packs: Vec::new(),
            session: None,
            opencode: None,
            timeout: None,
            research: None,
            lead_research: None,
            records: None,
            machines: None,
            verifying: false,
            browser: None,
            questions: None,
            commands: Default::default(),
            scope: Vec::new(),
            full: None,
            pictures: Vec::new(),
            rules: None,
            author: None,
            test_files: None,
            schema: None,
        }
    }

    /// The first message of this turn. A session that goes on and knows
    /// other project rules reads the current ones ahead of it.
    pub(crate) fn opening(&self) -> String {
        let mut prompt = self.prompt.clone();
        let line = self.records.as_ref().map(|g| g.bench.line());
        if let Some(line) = line.filter(|line| !line.is_empty()) {
            // The person's request stays last, and so does the answer a step
            // asks for; who the agent is stays first.
            match prompt.rfind("Current operator request:\n") {
                Some(at) => prompt.insert_str(at, &line),
                None => match prompt.find('\n') {
                    Some(at) => prompt.insert_str(at + 1, &line),
                    None => prompt = format!("{prompt}\n{line}"),
                },
            }
        }
        match &self.rules {
            Some(rules) => rules.opening(&prompt),
            None => prompt,
        }
    }

    /// Whose turn this is: its seat in reviewed work, else the chat's role.
    pub(crate) fn role(&self) -> &str {
        let seat = self.rules.as_ref().map(|rules| rules.seat());
        seat.filter(|s| !s.is_empty())
            .or(self.records.as_ref().map(|grant| grant.role()))
            .unwrap_or_default()
    }

    /// All project rules, for the harness's system slot, and for the same
    /// roles the line that says the project has test files.
    pub(crate) fn system(&self) -> Option<String> {
        let rules = self.rules.as_ref()?.system();
        let tests = self.test_files.as_ref().and_then(|t| t.line());
        match (rules, tests) {
            (Some(rules), Some(tests)) => Some(format!("{rules}\n{tests}")),
            (rules, tests) => rules.or(tests),
        }
    }

    /// The folder this turn's `SF_TEST_FILES` names.
    pub(crate) fn test_files(&self) -> Option<&Path> {
        self.test_files.as_ref()?.view.as_deref()
    }

    /// The seat whose rules this job's turns get, messages into them too.
    pub(crate) fn hold(&mut self, rules: Option<crate::rules::Rules>) {
        if let Some(inbox) = self.inbox.as_mut() {
            inbox.rules = rules.clone();
        }
        self.rules = rules;
    }

    /// The model that runs it.
    pub(crate) fn lead(&self) -> crate::models::Lead {
        crate::models::Lead {
            provider: self.provider.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
        }
    }

    /// Whether this turn gets a shell. The tool-less kinds and the steps on
    /// a Dependabot PR (which must never run package scripts) do not.
    pub(crate) fn shell(&self) -> bool {
        !self.snapshot() && !self.bot_pr
    }

    /// An Ask, or a delivery's review, planning, conclusion, report or
    /// liberty check: a shell to look at anything, on a host whose files the
    /// operating system keeps read-only (`confine::ReadOnly`).
    pub(crate) fn investigates(&self) -> bool {
        matches!(self.kind.as_str(), "ask" | "review") && self.shell()
    }

    fn snapshot(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "snapshot" | "small" | "ops" | "research"
        )
    }

    // Isolated turns start fresh, away from the project's checkout. Review
    // gets a copy of the candidate, the others an empty folder.
    fn isolated(&self) -> bool {
        self.kind == "review" || self.snapshot()
    }
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Outcome {
    pub readings_saved: bool,
    pub base: String,
    pub tree: String,
    pub answer: String,
    /// What it had answered before an update of the person opened another turn.
    /// It stands above `answer`. The host acts on `answer` alone.
    pub earlier: String,
    /// What the person should know about how the turn ended.
    pub note: Option<String>,
    /// An update of the person may not have reached the agent. The answer is
    /// shown, but the host acts on nothing in it.
    pub unheard: bool,
    pub question: Option<String>,
    pub telemetry: crate::models::Telemetry,
    pub session: Option<Uuid>,
    pub compacted: bool,
    pub diff: String,
    /// The patch instead of `diff` when a develop step's holds a vault value:
    /// never stored, only read for where the value is.
    #[serde(skip)]
    pub held: Option<String>,
    pub verification: String,
    pub checks: Vec<checks::Receipt>,
    /// The failed checks, and whether each failed on the base too.
    pub before: Vec<checks::Before>,
    pub verified: bool,
    pub blocked: bool,
    pub success: bool,
}

/// Beside a review's read-only `candidate/`: its own writable copy, for
/// tests and builds that write where the project is. Dropped with the step.
const WORK: &str = "work";

#[derive(Default)]
struct Reply {
    answer: String,
    earlier: String,
    telemetry: crate::models::Telemetry,
    session: Uuid,
    compacted: bool,
    /// The harness closed properly after its answer.
    clean: bool,
    /// An update of the person that the agent may not have got.
    unheard: bool,
    /// A command of an earlier turn that waited for the person in vain.
    question: Option<String>,
}

/// Put `answer` below what was answered `earlier`.
pub(crate) fn below(earlier: &str, answer: &str) -> String {
    let both = [earlier, answer];
    both.into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Outcome {
    /// Everything it answered as one text, where the host reads no requests
    /// from it.
    pub(crate) fn whole(mut self) -> Self {
        self.answer = below(&std::mem::take(&mut self.earlier), &self.answer);
        self
    }
}

// The database supplies an exact, previously observed native ID. Do not
// accept names, switch sessions, or retry a potentially completed operation.
fn session_id(raw: &serde_json::Value, expected: Option<Uuid>) -> Result<Uuid> {
    let id = raw
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .filter(|id| !id.is_nil())
        .context("The provider did not return a valid session ID")?;
    ensure!(
        expected.is_none_or(|session| session == id),
        "The provider returned a different session. The turn was stopped without replay"
    );
    Ok(id)
}

pub async fn init_repo(path: &Path) -> Result<()> {
    timeout(Duration::from_secs(10), git::initialize(path))
        .await
        .context("Git initialization timed out")?
}

pub(crate) async fn base_revision(repo: &Path, worktree: &Path) -> Result<String> {
    git::base_revision(repo, worktree).await
}

pub(crate) async fn place(repo: &Path, path: &Path, commit: &str) -> Result<()> {
    timeout(Duration::from_secs(300), git::place(repo, path, commit))
        .await
        .context("Timed out creating the worktree")?
}

pub(crate) async fn unplace(repo: &Path, path: &Path) -> Result<()> {
    git::unplace(repo, path).await
}

pub(crate) use git::Merged;

/// `tree` merged with the default branch at `tip`: see `git::merged_onto`. A
/// result this host could not deliver (its size, a secret) is an error.
pub(crate) async fn merged_onto(
    repo: &Path,
    from: &str,
    tree: &str,
    tip: &str,
) -> Result<Option<Merged>> {
    let work = async {
        let merged = git::merged_onto(repo, from, tree, tip).await?;
        if let Some(merged) = &merged {
            let at = git::Checkout {
                path: repo.to_owned(),
                base: tip.to_owned(),
            };
            clean(at.patch(&merged.tree).await?)?;
        }
        Ok(merged)
    };
    timeout(Duration::from_secs(120), work)
        .await
        .context("Timed out merging the default branch")?
}

/// What every candidate's evidence opens with: what was checked.
fn evidence(base: &str, tree: &str) -> String {
    format!("Base commit {base}\nCandidate tree {tree}\n")
}

/// Move this work's worktree to that merge: the new candidate.
pub(crate) async fn sync(
    job: &Job,
    before: Option<&str>,
    tip: &str,
    tree: &str,
) -> Result<Outcome> {
    let work = async {
        git::sync(&job.worktree, before, tip, tree).await?;
        let checkout = git::Checkout::prepare(job).await?;
        let tree = checkout.snapshot().await?;
        let diff = clean(checkout.patch(&tree).await?)?;
        Ok(Outcome {
            verification: evidence(&checkout.base, &tree),
            base: checkout.base,
            tree,
            diff,
            ..Outcome::default()
        })
    };
    timeout(Duration::from_secs(300), work)
        .await
        .context("Timed out moving the worktree")?
}

pub(crate) async fn file_at(
    repo: &Path,
    revision: &str,
    name: &str,
    limit: usize,
) -> Result<Option<String>> {
    git::file_at(repo, revision, name, limit).await
}

pub async fn validate_repo(path: &Path) -> Result<String> {
    timeout(Duration::from_secs(10), git::validate_repo(path))
        .await
        .context("Git repository check timed out")?
}

pub(crate) async fn origin(path: &Path) -> Option<String> {
    timeout(Duration::from_secs(3), git::origin(path))
        .await
        .ok()?
        .ok()
}

pub(crate) async fn list_worktrees(repo: &Path) -> Result<String> {
    timeout(Duration::from_secs(5), git::list_worktrees(repo))
        .await
        .context("Git worktree inspection timed out")?
}

pub enum Activity {
    Check(Option<serde_json::Value>, tokio::sync::oneshot::Sender<()>),
    Stage(String),
    Message(String),
    /// Nothing new for `SF_TIMEOUT`. `stalled`: its processes are idle too.
    Quiet {
        stalled: bool,
    },
    /// Something new after that.
    Moving,
}

struct Progress {
    channel: mpsc::Sender<Activity>,
    readings: crate::models::reserve::Readings,
    count: AtomicUsize,
    /// When this step started, and milliseconds from then to its latest
    /// sign of progress: any provider event, stage or usage reading.
    started: tokio::time::Instant,
    seen: AtomicU64,
    /// The latest reset of a window this turn reported as fully used.
    reset: std::sync::atomic::AtomicI64,
    /// The turn's context readings (`context`).
    context: std::sync::Mutex<crate::compaction::Reading>,
    /// The run this step belongs to, for exposure findings from any task.
    scope: detect::Scope,
    calls: std::sync::Mutex<taps::Calls>,
}

impl Progress {
    fn new(channel: mpsc::Sender<Activity>, readings: crate::models::reserve::Readings) -> Self {
        Self {
            channel,
            readings,
            count: AtomicUsize::new(0),
            started: tokio::time::Instant::now(),
            seen: AtomicU64::new(0),
            reset: std::sync::atomic::AtomicI64::new(0),
            context: Default::default(),
            scope: detect::current(),
            calls: Default::default(),
        }
    }

    /// The agent called one of its tools.
    fn called(&self, count: impl FnOnce(&mut taps::Calls)) {
        count(&mut self.calls.lock().expect("a turn's calls"));
    }

    /// Hand text that reached the agent's context to the exposure scanner.
    /// Never waits and never changes `text`; a harness tap is this one call:
    /// `progress.exposure(surface, direction, detail, text)` with the tool
    /// name (or place), how the text arrived, a path or the command (cleaned
    /// before it is kept) and the raw text, before any redaction.
    pub(crate) fn exposure(
        &self,
        surface: &'static str,
        direction: Direction,
        detail: &str,
        text: &str,
    ) {
        detect::seen(
            At::new(surface, direction).scope(self.scope).detail(detail),
            text,
        );
    }

    /// What one of the agent's own tools showed it (`taps`). Code and logs are
    /// full of `password = …`, so here only a real key counts.
    fn tool_output(&self, direction: Direction, detail: &str, text: &str) {
        let surface = match direction {
            Direction::File => "file",
            _ => "command",
        };
        let at = At::new(surface, direction).scope(self.scope);
        detect::seen(at.detail(detail).real(), text);
    }

    /// Progress nobody reads, for unit tests.
    #[cfg(test)]
    fn quiet() -> Self {
        Self::new(mpsc::channel(256).0, Default::default())
    }

    fn touch(&self) {
        let ms = self.started.elapsed().as_millis() as u64;
        self.seen.fetch_max(ms, Ordering::Relaxed);
    }

    /// Resolves once a step with a `limit` has run that long. Time spent
    /// `waited` for the person is not the step's.
    async fn expired(&self, limit: Option<Duration>, waited: impl Fn() -> Duration) {
        let Some(limit) = limit else {
            return std::future::pending().await;
        };
        loop {
            let due = self.started + limit + waited();
            if tokio::time::Instant::now() >= due {
                return;
            }
            tokio::time::sleep_until(due).await;
        }
    }

    /// Report a quiet turn without interrupting the model or its tools.
    async fn silence(&self, every: Duration, started: &process::Started) {
        /// The part of one processor a command that really works uses.
        const WORKS: f64 = 0.05;
        let mut told = Duration::ZERO;
        let mut before = (tokio::time::Instant::now(), started.processor().await);
        loop {
            let seen = Duration::from_millis(self.seen.load(Ordering::Relaxed));
            let silent = self.started.elapsed().saturating_sub(seen);
            let now = (tokio::time::Instant::now(), started.processor().await);
            if silent < every {
                if !told.is_zero() {
                    let _ = self.channel.send(Activity::Moving).await;
                }
                told = Duration::ZERO;
            } else if silent >= told + every {
                told = silent;
                let line = format!("Nothing new for {}. Still running.", span(silent));
                let _ = self.channel.try_send(Activity::Stage(line));
                let used = now.1.saturating_sub(before.1);
                let stalled = used < (now.0 - before.0).mul_f64(WORKS);
                let _ = self.channel.send(Activity::Quiet { stalled }).await;
            }
            before = now;
            tokio::time::sleep(
                every
                    .saturating_sub(silent.saturating_sub(told))
                    .max(every / 8),
            )
            .await;
        }
    }

    fn limits(&self, windows: Option<serde_json::Value>) {
        self.touch();
        if let Some(at) = windows.as_ref().and_then(limits::full_reset) {
            self.reset.fetch_max(at, Ordering::Relaxed);
        }
        self.readings.update(windows);
    }

    /// The turn ended at the provider's limit.
    fn limited(&self, provider: &str) -> anyhow::Error {
        let at = self.reset.load(Ordering::Relaxed);
        limits::Limited::error(provider, (at > 0).then_some(at))
    }

    fn stage(&self, message: &str) {
        self.touch();
        self.exposure("progress", Direction::Model, "", message);
        let message = scrub(message).into_owned();
        let _ = self.channel.try_send(Activity::Stage(message));
    }

    // Scan a public message at its provider boundary, not its growing preview
    // or the copies returned by later phases of the same run.
    fn answer(&self, text: &str) {
        self.exposure("answer", Direction::Model, "", text);
    }

    fn preview(&self, text: &str) {
        self.touch();
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        // Redact the whole message first so a value cut by the excerpt limit
        // cannot survive as an unmatched prefix.
        let text = scrub(text);
        let mut line = text[..text.floor_char_boundary(2048)].replace('\0', "");
        if text.len() > 2048 {
            line.push('…');
        }
        let _ = self.channel.try_send(Activity::Message(line));
    }

    fn note(&self, message: &str) {
        self.touch();
        // Never block a child's output pipe on a busy UI or recorder.
        match self.count.fetch_add(1, Ordering::Relaxed) {
            0..80 => self.stage(message),
            80 => self.stage("Further tool events omitted for this turn"),
            _ => {}
        }
    }
}

pub struct Proofs<'a> {
    pub app: &'a crate::App,
    pub run: Uuid,
    pub round: usize,
    pub receipt: &'a drive::Receipt,
}

/// Reviewed deliveries checkpoint each boundary before the next external action.
/// No clock bounds a step or the whole delivery.
pub enum Phase<'a> {
    Direct,
    /// The host has already opened the lead's actual candidate. A delegated
    /// edit is captured by that lead once all its workers have stopped.
    Subagent,
    Develop,
    Check(Box<Outcome>),
    Review {
        candidate: &'a Outcome,
        repair: Option<&'a str>,
        proofs: Option<Proofs<'a>>,
    },
}

static QUIET: AtomicU64 = AtomicU64::new(7200);

/// `SF_TIMEOUT`: how long a step can show nothing before the chat says so.
pub fn configure_quiet(seconds: u64) {
    QUIET.store(seconds.max(1), Ordering::Relaxed);
}

pub(crate) fn quiet() -> Duration {
    Duration::from_secs(QUIET.load(Ordering::Relaxed))
}

/// How long a key lease for a step lasts. Dropping the lease, when the run
/// ends in any way, revokes it. Only a step with a clock ends it sooner.
pub(crate) fn lease_time(limit: Option<Duration>) -> Duration {
    const DAY: u64 = 24 * 3600;
    limit.map_or(Duration::from_secs(365 * DAY), |limit| {
        limit + Duration::from_secs(300)
    })
}

/// A short, readable duration for operator messages.
pub fn span(limit: Duration) -> String {
    match limit.as_secs() {
        s @ 0..120 => format!("{s} s"),
        s if s % 3600 == 0 => format!("{} h", s / 3600),
        s => format!("{} min", s / 60),
    }
}

pub async fn run(
    job: &Job,
    phase: Phase<'_>,
    progress: mpsc::Sender<Activity>,
    readings: crate::models::reserve::Readings,
    mut cancel: watch::Receiver<bool>,
) -> Result<Outcome> {
    ensure!(
        job.isolated() || matches!(job.kind.as_str(), "ask" | "build" | "sprint"),
        "Unknown assignment type"
    );
    ensure!(
        matches!(job.provider.as_str(), "claude" | "codex" | "opencode"),
        "Unknown provider"
    );
    ensure!(
        (job.kind == "research") == job.research.is_some(),
        "Invalid research permissions"
    );
    let progress = Progress::new(progress, readings);
    // A value stored or rotated before this run is already in the needle set.
    scrub::settle().await;
    let waited = || {
        let questions = job.inbox.as_ref().and_then(|i| i.questions.as_ref());
        questions.map_or(Duration::ZERO, crate::held::Grant::waited)
    };
    let started = process::Started::default();
    let stall_after = (!matches!(&phase, Phase::Check(_))).then(|| {
        let seconds = crate::scheduler::memory::test_reading("SF_STALL_WAIT")
            .and_then(|seconds| seconds.trim().parse().ok())
            .unwrap_or(if matches!(&phase, Phase::Direct) {
                crate::standstill::CHAT_STALL
            } else {
                crate::standstill::STEP_STALL
            });
        Duration::from_secs_f64(seconds)
    });
    let quiet_after = stall_after.map_or(quiet(), |after| quiet().min(after));
    let done: Result<Outcome> = async {
        let work = process::STARTED.scope(started.clone(), deliver(job, phase, &progress));
        Ok(tokio::select! {
            biased;
            Ok(_) = cancel.wait_for(|requested| *requested) => bail!("Run cancelled"),
            result = work => result?,
            _ = progress.silence(quiet_after, &started) => unreachable!(),
            _ = progress.expired(job.timeout, waited) => {
                bail!("This turn ran past the {} limit and was stopped.", span(job.timeout.unwrap_or_default()))
            }
        })
    }
    .await;
    // However the turn ended, what it measured is read.
    if let Some(grant) = job.records.as_ref().filter(|g| !g.delegated()) {
        let (db, role) = (&grant.reader().0.db, job.role());
        crate::benchmarks::store(db, &grant.bench, grant.run(), role).await;
        if done.is_err() {
            for note in grant.bench.unheard() {
                crate::receipt::later(db, grant.run(), Some(role), &note).await;
            }
        }
    }
    // An answer it did not get comes when this seat starts again.
    if let Some(marks) = &job.marks {
        marks.leave(job.role()).await;
    }
    let mut out = done?;
    // Whatever a provider, check or remote runner returned, nothing readable
    // reaches the database with a vault value in it. The diff is blocked, not
    // rewritten, in `deliver`. Local and remote check output was scanned
    // before redaction in full::Log. Don't count it again in the report.
    // A question comes from the answer or from fields already scanned by held.
    out.answer = scrub::scrub_owned(out.answer);
    out.earlier = scrub::scrub_owned(out.earlier);
    out.verification = scrub::scrub_owned(out.verification);
    out.question = out.question.map(scrub::scrub_owned);
    Ok(out)
}

async fn invoke(job: &Job, cwd: &Path, progress: &Progress) -> Result<Outcome> {
    if job.session.is_some() {
        progress.stage("Resuming the saved provider session");
    }
    // The peak resident memory of this turn's processes tunes the scheduler.
    let peak = crate::scheduler::memory::Peak::watch(cwd);
    let aside = process::aside(job);
    let place = aside.as_deref().unwrap_or(cwd);
    let shown = if let Some(full) = &job.full {
        // An Ask without a checkout uses a private aside. Never stage
        // files in the original repository if that directory is unavailable.
        ensure!(
            job.kind != "ask" || aside.is_some() || cwd == job.worktree || job.snapshot(),
            "Cannot prepare the private folder for this chat."
        );
        Some(full.show(place).await)
    } else {
        None
    };
    // What it is told about benchmarks. A turn from before `sc benchmark save`
    // left them in the folder it works in and a review's own copy, never in
    // the project's own folder: they are read when this ends.
    let _bench = match &job.records {
        Some(grant)
            if job.shell()
                && !grant.delegated()
                && !job.closing
                && (aside.is_some() || job.kind == "review" || job.worktree.exists()) =>
        {
            let work = cwd.join(WORK);
            let mut places = vec![place];
            if job.kind == "review" && work.is_dir() {
                places.push(&work);
            }
            let (db, run) = (&grant.reader().0.db, grant.run());
            let lasting = job.kind != "review";
            Some(
                crate::benchmarks::open(
                    db,
                    &grant.bench,
                    (run, job.role()),
                    job.session,
                    &places,
                    job.marks.as_ref().is_some_and(|m| m.has("benchmark")),
                    lasting,
                )
                .await,
            )
        }
        _ => None,
    };
    if let Some(rules) = &job.rules {
        // A closing turn has the chat's system text and its one task: no news
        // about the rules, and nothing of it is remembered for the chat.
        rules.brief(job.session.filter(|_| !job.closing)).await?;
    }
    if let (Some(inbox), Some(staged)) = (&job.inbox, &shown) {
        *inbox.place.lock().expect("a turn's folder") = Some((staged.0.clone(), aside.is_some()));
    }
    crate::scheduler::subagents::executing(true).await?;
    let provider = async {
        let mut reply = provide(job, cwd, progress).await?;
        if let Some(inbox) = &job.inbox {
            while let Some(update) = inbox.rest().await? {
                reply = Box::pin(go_on(job, inbox, cwd, progress, reply, update)).await?;
                if reply.unheard {
                    inbox.close().await?;
                    break;
                }
            }
        }
        Ok::<_, anyhow::Error>(reply)
    };
    // Keep the largest provider future out of both the helper scope and
    // its wrapper. Carrying it inline can exhaust the debug runner's stack.
    let reply = crate::helpers::within(job, cwd, Box::pin(provider)).await;
    crate::scheduler::subagents::executing(false).await?;
    if let Some(staged) = shown {
        staged.hide().await;
    }
    let mut reply = reply?;
    if let Some(marks) = &job.marks {
        reply.answer = marks.words(reply.answer);
    }
    if let Some(rules) = &job.rules
        && !job.closing
    {
        rules.given(reply.session, reply.compacted).await?;
    }
    reply.telemetry.peak_rss(peak.kb());
    reply.telemetry.context = progress.take_context();
    reply.telemetry.calls = Some(*progress.calls.lock().expect("a turn's calls"));
    if let Some(window) = reply.telemetry.context.window {
        crate::compaction::learn(&job.provider, job.model.as_deref(), window);
    }
    // Research has separate adapters that return only the finished text. An
    // audit session at its desk answers to nobody: its last words go nowhere.
    if job.research.as_ref().is_some_and(|child| !child.at_desk()) {
        progress.answer(&reply.answer);
    }
    let asked = crate::held::finish(job).await?;
    // Edits that an update should have changed wait for the person.
    let waits = (reply.unheard && job.kind != "ask").then(|| UNHEARD.to_owned());
    let note = if reply.unheard {
        Some("Your last update may not have arrived. Check the reply.".to_owned())
    } else {
        (!reply.clean).then(|| {
            let name = limits::provider_name(&job.provider);
            format!("{name} did not close properly after this answer.")
        })
    };
    Ok(Outcome {
        readings_saved: true,
        base: String::new(),
        tree: String::new(),
        telemetry: reply.telemetry,
        answer: scrub::scrub_owned(reply.answer),
        earlier: scrub::scrub_owned(reply.earlier),
        note,
        unheard: reply.unheard,
        question: reply.question.or(asked).or(waits),
        session: (!job.snapshot()).then_some(reply.session),
        compacted: reply.compacted,
        diff: String::new(),
        held: None,
        verification: String::new(),
        checks: Vec::new(),
        before: Vec::new(),
        verified: false,
        blocked: false,
        success: true,
    })
}

async fn provide(job: &Job, cwd: &Path, progress: &Progress) -> Result<Reply> {
    match job.provider.as_str() {
        "claude" => claude::invoke(job, cwd, progress).await,
        "opencode" => opencode::invoke(job, cwd, progress).await,
        "codex" => codex::invoke(job, cwd, progress).await,
        _ => bail!("Unknown provider"),
    }
}

/// Opens the turn that brings an update the last answer did not see.
const LATE: &str = "An update from the person came while you were finishing your last answer. The person reads that answer above your next one. If you had not taken this update into account, do so now and say what changed. What you did with sc before still stands: do not do it again.\n";

const UNHEARD: &str = "Your last update may not have reached the agent, so this work stops here. Should it be sent again, or does the work go on without it?";

/// One more turn in the session that just answered, with an update the answer
/// did not see. The answer stays, also when this turn fails.
async fn go_on(
    job: &Job,
    inbox: &crate::steering::Inbox,
    cwd: &Path,
    progress: &Progress,
    mut reply: Reply,
    update: crate::steering::Input,
) -> Result<Reply> {
    progress.stage("Going on with your update");
    let id = update.id;
    let words = reply.answer.clone();
    inbox.stands(&scrub(&words)).await?;
    // The next turn is another invocation, with questions of its own.
    let asked = crate::held::finish(job).await?;
    reply.question = reply.question.or(asked);
    let later = async {
        let update = inbox.dispatch(update).await?;
        *inbox.opening.lock().expect("a turn's opening") = Some(id);
        let next = Job {
            prompt: format!("{LATE}{}", update.body),
            pictures: update.pictures,
            session: Some(reply.session),
            ..job.clone()
        };
        provide(&next, cwd, progress).await
    }
    .await;
    match later {
        Ok(mut later) => {
            inbox.opened().await?;
            later.telemetry.after(reply.telemetry);
            later.compacted |= reply.compacted;
            later.earlier = below(&reply.earlier, &words);
            later.question = reply.question;
            Ok(later)
        }
        // The turn goes on after the limit, and opens with what waits.
        Err(error) if error.is::<limits::Limited>() => {
            let unread = inbox.opening.lock().expect("a turn's opening").take();
            if let Some(id) = unread {
                inbox.again(id).await?;
                // Another model may take over, without this session.
                progress.preview(&words);
            }
            Err(error)
        }
        Err(error) => {
            let reason = scrub::scrub_owned(format!("{error:#}"));
            eprintln!("An answer stands, but the turn on the update after it failed: {reason}");
            reply.unheard = true;
            Ok(reply)
        }
    }
}

async fn confirm(checkout: &git::Checkout, candidate: &Outcome) -> Result<()> {
    ensure!(
        checkout.base == candidate.base && checkout.snapshot().await? == candidate.tree,
        "Candidate changed. Review the saved patch and run a fresh check."
    );
    Ok(())
}

pub(crate) async fn planned_checkout(job: &Job) -> Result<Outcome> {
    let checkout = git::Checkout::prepare(job).await?;
    let tree = checkout.snapshot().await?;
    let diff = clean(checkout.patch_from(&checkout.base, &tree, false).await?)?;
    Ok(Outcome {
        base: checkout.base,
        tree,
        diff,
        ..Outcome::default()
    })
}

pub async fn confirm_delivery(job: &Job, candidate: &Outcome) -> Result<()> {
    timeout(Duration::from_secs(30), async {
        ensure!(
            job.worktree.try_exists()?,
            "The candidate worktree is missing"
        );
        confirm(&git::Checkout::prepare(job).await?, candidate).await
    })
    .await
    .context("Timed out confirming the candidate")?
}

pub(crate) async fn change_size(job: &Job, from: &str, tree: &str) -> Result<String> {
    let stat = git::query(
        &job.worktree,
        &[
            "diff",
            "--shortstat",
            "--no-ext-diff",
            "--no-textconv",
            from,
            tree,
            "--",
            ".",
            ":(top,exclude).subfloor-outputs",
        ],
    )
    .await?;
    Ok(if stat.is_empty() {
        "unchanged"
    } else {
        stat.trim()
    }
    .to_owned())
}

/// The files that changed between two trees, a line each, for a session that
/// did not see the changes being made.
pub(crate) async fn changed_files(job: &Job, from: &str, tree: &str) -> Result<String> {
    let stat = git::query(
        &job.worktree,
        &[
            "diff",
            "--stat=120",
            "--stat-count=40",
            "--no-ext-diff",
            "--no-textconv",
            from,
            tree,
            "--",
            ".",
            ":(top,exclude).subfloor-outputs",
        ],
    )
    .await?;
    Ok(if stat.trim().is_empty() {
        "nothing yet".into()
    } else {
        stat.trim().to_owned()
    })
}

pub(crate) async fn review_diff(job: &Job, previous: &str, tree: &str) -> Result<String> {
    clean(
        git::Checkout::prepare(job)
            .await?
            .patch_from(previous, tree, false)
            .await?,
    )
}

// A patch is an artifact: rewriting it would corrupt it. Refuse it instead.
fn clean(diff: String) -> Result<String> {
    if scrub::contains_secret(&diff) {
        // Noted as a finding too; the refusal itself is unchanged.
        detect::seen(At::new("diff", Direction::Model), &diff);
    }
    ensure!(!scrub::contains_secret(&diff), scrub::BLOCKED);
    Ok(diff)
}

/// Read what a candidate adds, as it is printed (`Checkout::added`).
pub(crate) async fn added<F: Future<Output = Result<()>>>(
    job: &Job,
    tree: &str,
    read: impl FnOnce(tokio::process::ChildStdout) -> F,
) -> Result<()> {
    let mut cmd = git::Checkout::prepare(job).await?.added(tree);
    let (status, ..) = process::execute(&mut cmd, &[], read).await?;
    ensure!(status.success(), "Git ended with {status}");
    Ok(())
}

/// The candidate as the worktree holds it now, after the host changed a file.
pub(crate) async fn recapture(job: &Job, out: &mut Outcome) -> Result<()> {
    let checkout = git::Checkout::prepare(job).await?;
    let (tree, left) = checkout.capture().await?;
    out.diff = clean(checkout.patch(&tree).await?)?;
    out.base = checkout.base;
    out.verification = captured(&out.base, &tree, &left);
    out.tree = tree;
    Ok(())
}

/// The evidence of a new candidate, with the notes that stayed out of it.
fn captured(base: &str, tree: &str, left: &[String]) -> String {
    let mut text = evidence(base, tree);
    if !left.is_empty() {
        text += &format!(
            "Left out of the change, as an agent's own notes: {}.\n",
            left.join(", ")
        );
    }
    text
}

async fn deliver(job: &Job, phase: Phase<'_>, progress: &Progress) -> Result<Outcome> {
    if matches!(phase, Phase::Subagent) {
        ensure!(
            matches!(job.kind.as_str(), "ask" | "build")
                && job.mixed.is_none()
                && job.lead_research.is_none()
                && job.background.is_none()
                && job.inbox.is_none()
                && job.machines.is_none()
                && job.browser.is_none()
                && job.records.as_ref().is_none_or(|g| g.delegated())
                && job.worktree.is_dir()
                && job.repo == job.worktree,
            "Invalid subagent permissions"
        );
        return invoke(job, &job.worktree, progress).await;
    }
    if job.closing {
        ensure!(
            matches!(phase, Phase::Direct)
                && matches!(job.kind.as_str(), "ask" | "build" | "sprint")
                && job.session.is_some()
                && job.background.is_none()
                && job.inbox.is_none()
                && job.full.is_none(),
            "Invalid closing permissions"
        );
        // Where the session ran, as it is: no checkout is made for it.
        let cwd = if job.worktree.try_exists()? {
            job.worktree.clone()
        } else {
            tokio::fs::canonicalize(&job.repo)
                .await
                .context("Project directory unavailable")?
        };
        return invoke(job, &cwd, progress).await;
    }
    if job.snapshot() {
        ensure!(
            matches!(phase, Phase::Direct)
                && job.session.is_none()
                && job.background.is_none()
                && job.mixed.is_none()
                && job.inbox.is_none(),
            "Invalid snapshot permissions"
        );
        progress.stage(if job.research.is_some() {
            "Starting research"
        } else {
            "Reading the saved snapshot"
        });
        let empty = process::scratch()?;
        return invoke(job, empty.path(), progress).await;
    }
    if let Phase::Review {
        candidate,
        repair,
        proofs,
    } = phase
    {
        ensure!(
            job.kind == "review" && job.session.is_none() && job.background.is_none(),
            "Invalid review permissions"
        );
        let mut checkout = git::Checkout::prepare(job).await?;
        if job.maintenance || job.bot_pr {
            confirm(&checkout, candidate).await?;
        }
        checkout.base.clone_from(&candidate.base);
        // Never open the developer's checkout, ignored files or provider
        // sessions to review. Supply complete patches alongside the candidate.
        let scratch = process::scratch()?;
        let root = scratch.path();
        let code = root.join("candidate");
        tokio::fs::create_dir(&code).await?;
        git::task_copy(&checkout.path, &candidate.tree, &code).await?;
        if job.shell() {
            let work = root.join(WORK);
            git::work_copy(&checkout, &candidate.tree, &work).await?;
        }
        tokio::fs::write(root.join("changes.patch"), &candidate.diff).await?;
        if !job.scope.is_empty() {
            let dir = root.join("scope");
            tokio::fs::create_dir(&dir).await?;
            for (name, body) in &job.scope {
                tokio::fs::write(dir.join(name), body).await?;
            }
        }
        if let Some(repair) = repair {
            tokio::fs::write(root.join("repair.patch"), repair).await?;
        }
        if let Some(Proofs {
            app,
            run,
            round,
            receipt,
        }) = proofs
        {
            let path = root.join("proofs");
            tokio::fs::create_dir(&path).await?;
            drive::copy_proofs(app, run, round, receipt, &path).await?;
        }
        let reply = invoke(job, root, progress).await?;
        ensure!(
            checkout.copy_matches(&code, &candidate.tree).await?,
            "Review copy changed. The assessment was discarded."
        );
        return Ok(reply);
    }
    if let Phase::Check(candidate) = phase {
        ensure!(
            job.worktree.try_exists()?,
            "The candidate worktree is missing"
        );
        let mut checkout = git::Checkout::prepare(job).await?;
        if job.maintenance || job.bot_pr {
            confirm(&checkout, &candidate).await?;
        }
        checkout.base.clone_from(&candidate.base);
        return verify(job, progress, &checkout, *candidate, true).await;
    }
    let ask = job.kind == "ask";
    progress.stage(if ask {
        "Opening the checkout to investigate"
    } else {
        "Preparing the conversation worktree from committed code"
    });
    let mut checkout = git::Checkout::prepare(job).await?;
    if matches!(phase, Phase::Direct)
        && let Some(remote) = &job.remote
        && let Some(sqlx::types::Json(candidate)) = sqlx::query_scalar::<_, sqlx::types::Json<Outcome>>(
            "SELECT direct_candidate FROM runs WHERE id=$1 AND direct_candidate IS NOT NULL"
        ).bind(remote.run).fetch_optional(&remote.app.db).await?
    {
        confirm(&checkout, &candidate).await?;
        checkout.base.clone_from(&candidate.base);
        return verify(job, progress, &checkout, candidate, false).await;
    }
    let mut out = invoke(job, &checkout.path, progress).await?;
    // Reviewed work stops for a sign-in only the person can enter, when DEV
    // marks that. Everything else is a question that holds nobody.
    if let Some(marks) = &job.marks {
        out.question = marks.stops().await?.or(out.question);
    }
    if out.question.is_some() {
        out.blocked = true;
        out.success = false;
    }
    if ask {
        return Ok(out);
    }

    progress.stage("Recording the candidate and patch");
    out.base = checkout.base.clone();
    let mut left = Vec::new();
    let capture = async {
        (out.tree, left) = checkout
            .capture()
            .await
            .context("Cannot snapshot the candidate")?;
        out.diff = checkout.patch(&out.tree).await?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if let Err(error) = capture {
        if out.question.is_none() {
            return Err(error);
        }
        // Even a patch too large to export must not swallow a question.
        out.verification = format!("{error}. Inspect the conversation worktree.");
        return Ok(out);
    }
    // Reviewed work tells the agent once and goes on (delivery's `edit`).
    if matches!(phase, Phase::Develop) && scrub::contains_secret(&out.diff) {
        detect::seen(At::new("diff", Direction::Model), &out.diff);
        out.held = Some(std::mem::take(&mut out.diff));
        return Ok(out);
    }
    // Even with a question pending, a candidate holding a vault value stops here.
    out.diff = clean(std::mem::take(&mut out.diff))?;
    out.verification = captured(&out.base, &out.tree, &left);
    if let Some(note) = &out.note {
        out.verification += &format!("{note}\n");
    }
    if out.question.is_some() {
        out.verification
            .push_str("Stopped before the saved check for a decision from the person.");
        return Ok(out);
    }
    if matches!(phase, Phase::Develop) {
        return Ok(out);
    }
    verify(job, progress, &checkout, out, false).await
}

async fn verify(
    job: &Job,
    progress: &Progress,
    checkout: &git::Checkout,
    mut out: Outcome,
    reviewed: bool,
) -> Result<Outcome> {
    ensure!(
        !job.bot_pr || (reviewed && job.remote.is_none()),
        "Dependabot verification requires an isolated local check."
    );
    let follow_checkout = !reviewed || job.maintenance || job.bot_pr;
    let Some(check) = job.verify.as_deref().filter(|s| !s.trim().is_empty()) else {
        if reviewed || job.remote.is_some() {
            out.blocked = true;
        }
        out.verification
            .push_str("No saved check configured. This candidate is unverified.");
        progress.stage("No saved check configured");
        return Ok(out);
    };

    if !reviewed {
        let (ack, saved) = tokio::sync::oneshot::channel();
        let saved_candidate = if job.remote.is_some() {
            let clean = |text: String| scrub::scrub_owned(text.replace('\0', ""));
            out.answer = clean(std::mem::take(&mut out.answer));
            out.earlier = clean(std::mem::take(&mut out.earlier));
            out.note = out.note.map(clean);
            out.verification = clean(std::mem::take(&mut out.verification));
            Some(serde_json::to_value(&out)?)
        } else {
            None
        };
        progress
            .channel
            .send(Activity::Check(saved_candidate, ack))
            .await
            .map_err(|_| anyhow::anyhow!("Check recorder stopped"))?;
        saved.await.context("Could not save the check milestone")?;
    }
    let tree = &out.tree;
    if let Some(binding) = &job.named_checks {
        progress.stage("Running the configured checks in separate workspaces");
        let current = || crate::delivery::current(&binding.app, binding.run);
        let candidate = &out;
        let known = std::sync::Mutex::new(Vec::new());
        let known = &known;
        let evidence = checks::run(
            check,
            &binding.list,
            tree,
            |script, n, limit| async move {
                let keep = Keep::check(job, n);
                let whole = script.clone();
                progress.touch();
                current().await?;
                if follow_checkout {
                    confirm(checkout, candidate).await?;
                }
                let result = if let Some(remote) = &job.remote {
                    remote
                        .verify(
                            checkout,
                            tree,
                            &script,
                            &job.packs,
                            dev::Verification::Named,
                            &keep,
                        )
                        .await?
                } else {
                    let script = local_script(&script, job.bot_pr);
                    verify_copy(checkout, tree, &script, &job.packs, keep, current).await?
                };
                if follow_checkout {
                    confirm(checkout, candidate).await?;
                }
                current().await?;
                let (passed, mut log) = result.report(job.full.as_ref(), limit).await;
                if reviewed
                    && !passed
                    && let Some((was, note)) =
                        before(job, checkout, candidate, &whole, n, limit / 3).await?
                {
                    known.lock().unwrap_or_else(|e| e.into_inner()).push(was);
                    let room = log.floor_char_boundary(limit.saturating_sub(note.len()));
                    log.truncate(room);
                    log += &note;
                    current().await?;
                }
                Ok((passed, log))
            },
            |n| {
                // It was red before this change: the next checks can still say
                // something about it.
                let label = checks::label(Some(binding), n);
                known
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .any(|b: &checks::Before| b.red && b.label == label)
            },
        )
        .await?;
        let was = std::mem::take(&mut *known.lock().unwrap_or_else(|e| e.into_inner()));
        out.verification.push_str(&evidence.log);
        out.checks = evidence.checks;
        out.before = was;
        out.success = evidence.passed;
        out.verified = evidence.passed;
        out.blocked = evidence.blocked;
        return Ok(out);
    }
    let (mut passed, log) = if let Some(remote) = &job.remote {
        progress.stage("Checking the assigned dev runner and sending the candidate");
        match remote
            .verify(
                checkout,
                tree,
                check,
                &job.packs,
                if reviewed {
                    dev::Verification::Reviewed
                } else {
                    dev::Verification::Direct
                },
                &Keep::check(job, 1),
            )
            .await
        {
            Ok(result) => result.report(job.full.as_ref(), crate::full::WHOLE).await,
            Err(error) if error.is::<dev::MachineBusy>() => return Err(error),
            Err(error) => {
                out.blocked = true;
                out.verification.push_str(&format!(
                    "Cannot verify on the remote dev target. {error} No local check substituted."
                ));
                return Ok(out);
            }
        }
    } else {
        progress.stage("Running the saved check in an isolated local workspace");
        let script = local_script(check, job.bot_pr);
        let keep = Keep::check(job, 1);
        match verify_copy(checkout, tree, &script, &job.packs, keep, || async {
            if follow_checkout {
                confirm(checkout, &out).await?;
            }
            Ok(())
        })
        .await
        {
            Ok(result) => result.report(job.full.as_ref(), crate::full::WHOLE).await,
            Err(err) => {
                out.blocked = true;
                (false, format!("Cannot verify the local candidate. {err}"))
            }
        }
    };
    out.verification.push_str(&log);
    if reviewed
        && !passed
        && !out.blocked
        && let Some((was, note)) =
            before(job, checkout, &out, check, 1, crate::full::WHOLE / 3).await?
    {
        out.verification.push_str(&note);
        out.before = vec![was];
    }
    if follow_checkout
        && let after = checkout
            .snapshot()
            .await
            .context("Cannot confirm the candidate after verification")?
        && tree != &after
    {
        passed = false;
        out.blocked = true;
        out.verification.push_str(&format!(
            "\nThe workspace changed during verification. Final tree {after} requires fresh verification."
        ));
    }
    out.verified = passed;
    out.success = out.verified;
    progress.stage(if out.verified {
        "Saved check passed"
    } else {
        "Saved check did not verify this candidate"
    });
    Ok(out)
}

/// Whether the nth check, which failed on the candidate, fails on its base
/// too, and what to add to its log. An earlier round on the same base has
/// answered already. None where that cannot be told: a bot's code runs no
/// more than it must, and a check that cannot start says nothing.
async fn before(
    job: &Job,
    checkout: &git::Checkout,
    candidate: &Outcome,
    script: &str,
    n: usize,
    limit: usize,
) -> Result<Option<(checks::Before, String)>> {
    if job.bot_pr {
        return Ok(None);
    }
    let label = checks::label(job.named_checks.as_ref(), n);
    let said = |red: bool| {
        if red {
            "The same check fails on the base too, without this change."
        } else {
            "The same check passes on the base, without this change."
        }
    };
    if let Some(known) = candidate.before.iter().find(|b| b.label == label) {
        return Ok(Some((known.clone(), format!("\n\n{}\n", said(known.red)))));
    }
    let Ok(tree) = git::tree(checkout, &candidate.base).await else {
        return Ok(None);
    };
    let mut keep = Keep::check(job, n);
    keep.name = keep.name.replace(".log", "-before.log");
    // What the base measures is not the newest result.
    keep.bench = None;
    let ran = if let Some(remote) = &job.remote {
        remote
            .verify(
                checkout,
                &tree,
                script,
                &job.packs,
                if job.named_checks.is_some() {
                    dev::Verification::Named
                } else {
                    dev::Verification::Reviewed
                },
                &keep,
            )
            .await
    } else {
        verify_copy(checkout, &tree, script, &job.packs, keep, || async {
            Ok(())
        })
        .await
    };
    let ran = match ran {
        Ok(ran) => ran,
        Err(error) if error.is::<dev::MachineBusy>() => return Err(error),
        Err(_) => return Ok(None),
    };
    let (passed, log) = ran.report(job.full.as_ref(), limit).await;
    let was = checks::Before {
        label,
        red: !passed,
    };
    let note = if passed {
        format!("\n\n{}\n", said(false))
    } else {
        format!("\n\n{}\n{log}", said(true))
    };
    Ok(Some((was, note)))
}

enum Sandbox {
    Tests,
    Release,
    Offline,
}

/// Private home, PID tree and checkout. The host's Git administration
/// directory and runtime state stay outside, even for nested test runners.
fn sandbox(
    cwd: &Path,
    scratch: &scratch::Scratch,
    mode: Sandbox,
) -> Result<tokio::process::Command> {
    let mut cmd = process::command(Path::new("/usr/bin/bwrap"), cwd);
    let passwd = scratch.path().join("passwd");
    // initdb needs a username. Derive passwd, the directory and HOME
    // from one sandbox identity. A literal home next to "/workspace" in
    // the executable looks like a path from the machine that built it.
    let login = "subfloor";
    let home = Path::new("/home").join(login);
    let uid = unsafe { libc::getuid() };
    let gid = unsafe { libc::getgid() };
    std::fs::write(
        &passwd,
        format!(
            "{login}:x:{uid}:{gid}:Dev checks:{}:/bin/sh\n",
            home.display()
        ),
    )?;
    cmd.args([
        "--unshare-all",
        "--unshare-user",
        "--die-with-parent",
        "--new-session",
    ]);
    if matches!(mode, Sandbox::Tests) {
        // On Debian, even shared libraries under /usr (e.g. FFmpeg's
        // libblas) link through the system alternatives directory.
        cmd.args(["--ro-bind-try", "/etc/alternatives", "/etc/alternatives"]);
        // A page or window under test has the fonts it has outside.
        cmd.args(["--ro-bind-try", "/etc/fonts", "/etc/fonts"]);
        // Suites start their own sandboxes and parallel databases. Use
        // disposable disk space rather than sizing a tmpfs for the whole run.
        for path in ["tmp", "var/tmp"] {
            let dir = scratch.path().join(path);
            std::fs::create_dir_all(&dir)?;
            cmd.arg("--bind").arg(dir).arg(format!("/{path}"));
        }
    } else {
        cmd.args(["--disable-userns", "--size", "268435456", "--tmpfs", "/tmp"]);
    }
    if !matches!(mode, Sandbox::Offline) {
        cmd.arg("--share-net");
        // How a program finds a host and trusts its certificate.
        for path in [
            "/etc/resolv.conf",
            "/etc/nsswitch.conf",
            "/etc/ssl",
            "/etc/pki",
            "/etc/ca-certificates",
        ] {
            cmd.args(["--ro-bind-try", path, path]);
        }
        confine::no_ssh(&mut cmd);
    }
    for path in [
        "/usr",
        "/bin",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
        "/etc/hosts",
    ] {
        cmd.args(["--ro-bind-try", path, path]);
    }
    cmd.arg("--ro-bind")
        .arg(&passwd)
        .arg("/etc/passwd")
        .args(["--proc", "/proc", "--dev", "/dev"])
        .arg("--dir")
        .arg(&home)
        .args(["--setenv", "HOME"])
        .arg(&home)
        .arg("--bind")
        .arg(cwd)
        .args(["/workspace", "--ro-bind"])
        .arg(cwd.join(".git"))
        .args(["/workspace/.git", "--chdir", "/workspace"]);
    Ok(cmd)
}

pub async fn job_tree(cwd: &Path, edits: bool) -> Result<String> {
    timeout(Duration::from_secs(30), git::task_tree(cwd, edits)).await?
}

/// The command of a job and the folder it runs in, for as long as it runs.
pub async fn background_command(
    repo: &Path,
    tree: &str,
    argv: &[String],
    scratch: &scratch::Scratch,
    tests: &crate::test_files::Project,
) -> Result<(tokio::process::Command, impl Send + use<>)> {
    let checkout = git::Checkout {
        path: repo.to_owned(),
        base: String::new(),
    };
    let flat = git::flat(&checkout, tree).await?;
    let (checkout, tree) = flat
        .as_ref()
        .map_or((&checkout, tree), |f| (&f.checkout, f.tree.as_str()));
    let folder = kept::Folder::new(Some(tests.id), checkout, tree).await?;
    let mut cmd = sandbox(&folder.dir, scratch, Sandbox::Tests)?;
    if let Some(tests) = tests.all().await? {
        cmd.args(tests.sandbox_args());
    }
    cmd.arg("--").args(argv);
    Ok((cmd, folder))
}

fn check_setup(packs: &[String]) -> String {
    let mut setup = String::new();
    if packs.iter().any(|p| p == "linux") {
        setup.push_str("command -v git >/dev/null\n");
    }
    if packs.iter().any(|p| p == "pm2") {
        setup.push_str(
            "command -v pm2 >/dev/null\ncommand -v node >/dev/null\nexport PM2_HOME=/tmp/pm2\n",
        );
    }
    if packs.iter().any(|p| p == "postgres") {
        setup.push_str(include_str!("runner/postgres.sh"));
    }
    setup
}

/// The text of a tracked file at `tree`, or None where it has none.
pub(crate) async fn tracked(repo: &Path, tree: &str, path: &str) -> Result<Option<String>> {
    let mut cmd = git::git(repo);
    cmd.args(["cat-file", "blob", &format!("{tree}:{path}")]);
    let (status, out, _) =
        process::execute(&mut cmd, &[], |p| process::capture(p, 1 << 20)).await?;
    ensure!(!out.truncated, "{path} is too large to read");
    Ok(status
        .success()
        .then(|| String::from_utf8_lossy(&out.bytes).into_owned()))
}

/// The candidate's lockfiles at `tree` with their paths, read and compared,
/// never run. The outermost twenty: a repository can carry many examples.
pub(super) async fn lockfiles(repo: &Path, tree: &str) -> Result<Vec<(String, String)>> {
    let mut list = git::git(repo);
    list.args(["ls-tree", "-r", "-z", "--name-only", tree]);
    let (status, listed, _) =
        process::execute(&mut list, &[], |p| process::capture(p, 256 << 20)).await?;
    ensure!(
        status.success() && !listed.truncated,
        "The project's files could not be listed"
    );
    // Other files can have names that are not UTF-8.
    let listed = String::from_utf8_lossy(&listed.bytes);
    let mut paths: Vec<_> = listed
        .split_terminator('\0')
        .filter(|path| {
            let mut parts = path.rsplit('/');
            parts.next().is_some_and(|name| {
                crate::components::browser::LOCKFILES.contains(&name)
                    && parts.all(|folder| folder != "node_modules")
            })
        })
        .collect();
    paths.sort_by_key(|path| (path.matches('/').count(), *path));
    let mut files = Vec::new();
    for path in paths.into_iter().take(20) {
        let mut cmd = git::git(repo);
        cmd.args(["cat-file", "blob", &format!("{tree}:{path}")]);
        let (status, out, _) =
            process::execute(&mut cmd, &[], |p| process::capture(p, 64 << 20)).await?;
        if status.success() && !out.truncated {
            files.push((
                path.to_owned(),
                String::from_utf8_lossy(&out.bytes).into_owned(),
            ));
        }
    }
    Ok(files)
}

/// The browsers of the Playwright a Local check's project uses, fetched when
/// the host has prepared another version. None: the prepared ones fit.
async fn project_browsers(
    checkout: &git::Checkout,
    tree: &str,
    packs: &[String],
) -> Result<Option<crate::components::browser::Prepared>> {
    use crate::components::{browser, project_browsers};
    if !packs.iter().any(|p| p == browser::PACK) {
        return Ok(None);
    }
    let files = lockfiles(&checkout.path, tree).await?;
    match project_browsers::wanted(browser::local().map(|p| p.version), &files) {
        Some(version) => project_browsers::local(version).await.map(Some),
        None => Ok(None),
    }
}

// Keep package managers offline and without install scripts, so they say so
// at once. Set these inside the private Linux shell, including for named
// checks and Live drive. Only the operator's saved script follows them.
fn local_script(script: &str, bot_pr: bool) -> std::borrow::Cow<'_, str> {
    if bot_pr {
        format!(
            "export npm_config_ignore_scripts=true npm_config_offline=true YARN_ENABLE_SCRIPTS=0 CARGO_NET_OFFLINE=true UV_OFFLINE=1 PIP_NO_INDEX=1 GOPROXY=off\n{script}"
        )
        .into()
    } else {
        script.into()
    }
}

// Each check gets a copy of its own: exactly the candidate's files, beside the
// project's compiled code when it uses a kept folder. Reconfirm the candidate
// or access immediately before running the script, after potentially costly
// Git work.
async fn verify_copy<F: Future<Output = Result<()>> + Send>(
    checkout: &git::Checkout,
    tree: &str,
    script: &str,
    packs: &[String],
    keep: Keep<'_>,
    authorized: impl FnOnce() -> F,
) -> Result<checks::Execution> {
    let _lease = dev::lease(crate::environments::HERE).await;
    let flat = git::flat(checkout, tree).await?;
    let (checkout, tree) = flat
        .as_ref()
        .map_or((checkout, tree), |f| (&f.checkout, f.tree.as_str()));
    let browser = project_browsers(checkout, tree, packs).await?;
    let tests = match keep.tests {
        Some(project) => project.checks(&checkout.path, tree).await?,
        None => None,
    };
    let folder = kept::Folder::new(keep.kept, checkout, tree).await?;
    let dir = &folder.dir;
    ensure!(
        checkout.copy_matches(dir, tree).await?,
        "The candidate copy changed."
    );
    authorized().await?;
    // A check that failed or was stopped measured what it measured.
    let _left = keep
        .bench
        .and_then(|bench| Some(bench.reading(crate::benchmarks::folder(dir)?)));
    let mut result = check_dev_mode(dir, script, packs, true, &keep, browser, tests).await?;
    if let Some(note) = flat.as_ref().and_then(git::Flat::note) {
        result.head += &note;
    }
    let (changed, untracked) = checkout.check_copy(dir, tree, true).await?;
    if changed.as_ref().is_none_or(|paths| !paths.is_empty()) {
        return Err(checks::Stop::ChangedFiles.with_output(
            checks::changed_paths(changed.into_iter().flatten()),
            &result.log.end(checks::SETUP_LOG),
        ));
    }
    if result.passed {
        result.note = checks::new_paths(untracked);
    }
    Ok(result)
}

async fn check_dev(cwd: &Path, script: &str, packs: &[String]) -> Result<(bool, String)> {
    let keep = Keep::loose(false);
    let result = check_dev_mode(cwd, script, packs, false, &keep, None, None).await?;
    Ok(result.report(None, crate::full::WHOLE).await)
}

/// Where a check's whole output goes, and whether it reaches the network.
struct Keep<'a> {
    files: Option<&'a crate::full::Files>,
    name: String,
    online: bool,
    /// Takes what the check measured.
    bench: Option<&'a crate::benchmarks::Bench>,
    /// Whose test files the check gets.
    tests: Option<&'a crate::test_files::Project>,
    /// Whose kept folders the check uses. None: a fresh copy.
    kept: Option<Uuid>,
}

impl<'a> Keep<'a> {
    /// A check no chat reads: its output ends with it.
    fn loose(online: bool) -> Self {
        Self {
            files: None,
            name: String::new(),
            online,
            bench: None,
            tests: None,
            kept: None,
        }
    }

    /// The nth check of a turn. A dependency bot's code is untrusted: its
    /// checks stay offline and leave nothing for a later one.
    fn check(job: &'a Job, n: usize) -> Self {
        let name = format!("check-{n}.log");
        let files = job.full.as_ref();
        Self {
            files,
            name: files.map_or_else(|| name.clone(), |f| f.name(&name)),
            online: !job.bot_pr,
            bench: job.records.as_ref().map(|grant| &grant.bench),
            tests: job.test_files.as_ref().map(|t| &t.project),
            kept: job
                .test_files
                .as_ref()
                .filter(|_| !job.bot_pr)
                .map(|t| t.project.id),
        }
    }
}

async fn check_dev_mode(
    cwd: &Path,
    script: &str,
    packs: &[String],
    isolated: bool,
    keep: &Keep<'_>,
    browser: Option<crate::components::browser::Prepared>,
    tests: Option<crate::test_files::Set>,
) -> Result<checks::Execution> {
    let scratch = process::scratch()?;
    let mode = if keep.online {
        Sandbox::Tests
    } else {
        Sandbox::Offline
    };
    let mut cmd = sandbox(cwd, &scratch, mode)?;
    cmd.args(crate::components::browser::sandbox_args(packs, browser)?);
    if let Some(tests) = &tests {
        cmd.args(tests.sandbox_args());
    }
    cmd.args(["--", "/bin/sh", "-e", "-s"]);
    let mut setup = check_setup(packs);
    // A red assertion is reviewable. A sandbox that never reached the
    // configured command cannot be mistaken for a failing product test.
    let marker = format!("subfloor-{}\n", Uuid::new_v4());
    if isolated {
        setup.push_str(&format!("printf '%s' '{marker}'\n"));
    }
    setup.push_str(script);
    let mut log = crate::full::Log::create(keep.files, &keep.name, "local saved check")?;
    // What comes before the marker belongs to the add-ons' preparation.
    let mut started = !isolated;
    let mut before = Vec::new();
    let status = process::follow(&mut cmd, setup.as_bytes(), |bytes| {
        if started {
            return Ok(log.push(bytes)?);
        }
        before.extend_from_slice(bytes);
        let at = before
            .windows(marker.len())
            .position(|w| w == marker.as_bytes());
        if let Some(at) = at {
            started = true;
            log.push(&before[..at])?;
            log.push(&before[at + marker.len()..])?;
            before = Vec::new();
        } else if before.len() > 1 << 20 {
            // Preparation says little; its end is what explains a failure.
            before.drain(..512 << 10);
        }
        Ok(())
    })
    .await?;
    log.push(&before)?;
    let log = log.finish()?;
    let head = format!("Local saved check ({status})\n");
    if !started {
        return Err(checks::Stop::NotStarted.with_output(
            format!(
                "The configured check did not start. {head}{}",
                log.end(crate::full::WHOLE)
            ),
            &log.end(checks::SETUP_LOG),
        ));
    }
    if isolated && let Some(code @ (126 | 127)) = status.code() {
        return Err(checks::Stop::Unavailable(code.into()).with_output(
            format!(
                "Missing or non-executable dev command. {head}{}",
                log.end(crate::full::WHOLE)
            ),
            &log.end(checks::SETUP_LOG),
        ));
    }
    Ok(checks::Execution {
        passed: status.success(),
        code: status.code().map(i64::from),
        head,
        log,
        note: String::new(),
    })
}
