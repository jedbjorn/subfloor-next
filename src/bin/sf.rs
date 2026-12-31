//! Local operator CLI. Uses the same API and permissions as the desktop.
use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use reqwest::{Client, RequestBuilder, Response, redirect::Policy};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

#[path = "sf/acceptance.rs"]
mod acceptance;
#[path = "sf/benchmarks.rs"]
mod benchmarks;
#[path = "sf/diagnostics.rs"]
mod diagnostics;
#[path = "../docs.rs"]
pub mod docs;
#[path = "sf/fleet.rs"]
mod fleet;
#[path = "sf/github.rs"]
mod github;
#[path = "sf/helpers.rs"]
mod helpers;
#[path = "../labels.rs"]
mod labels;
#[path = "sf/legacy.rs"]
mod legacy;
#[path = "sf/maintenance.rs"]
mod maintenance;
#[path = "sf/ops.rs"]
mod ops;
#[path = "sf/questions.rs"]
mod questions;
#[path = "sf/research.rs"]
mod research;
#[path = "sf/sprint.rs"]
mod sprint;
#[path = "sf/tailnet.rs"]
mod tailnet;
#[path = "sf/test_files.rs"]
mod test_files;
#[path = "sf/vault.rs"]
mod vault;

#[derive(Parser)]
#[command(version, about = "Manage the local Subfloor host")]
struct Args {
    #[arg(long, env = "SF_PORT", default_value_t = 39170)]
    port: u16,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Read the bundled Subfloor guides offline
    Docs {
        /// List all sections and their app links
        #[arg(long, conflicts_with = "topic")]
        list: bool,
        /// Feature name or exact page#section, e.g. "live drive" or admin#live-drive
        topic: Vec<String>,
    },
    /// Overview for the tray
    Status,
    /// Check host disk space, stored outputs and conversation worktrees
    Disk {
        /// Include up to five of your largest worktrees in this project
        project: Option<Uuid>,
    },
    /// Manage private, imported production health summaries on this host
    #[command(subcommand)]
    Diagnostics(diagnostics::Command),
    /// Inspect updates on this server or request one action across all projects
    HarnessUpdates {
        #[command(subcommand)]
        action: Option<HarnessAction>,
    },
    /// Read private AI execution times and original forecasts for this project
    Timing { project: Uuid },
    /// Read usage and available models for the local operator
    Usage {
        /// Query Codex for a current reading first
        #[arg(long)]
        refresh: bool,
    },
    /// List the models each harness offers you now, as the pickers show them
    Models,
    /// Locate the private CLI home for an accepted server member
    Profile { login: String },
    /// List projects, IDs, verification targets, modes and seats
    Projects,
    /// List this project's roadmap features and stable numbers
    Features { project: Uuid },
    /// Show the project's mode and seats, or set the mode as a project admin.
    /// A smaller team lets running work finish on the seats it drains.
    Team {
        project: Uuid,
        /// solo, small (1 PLN, 2 DEV, 1 REV) or large (2 PLN, 4 DEV, 3 REV)
        #[arg(value_enum)]
        mode: Option<TeamMode>,
    },
    /// Build with your saved delivery choices. Use sf run for an independent one-off assignment.
    Build {
        project: Uuid,
        prompt: String,
        #[command(flatten)]
        options: RunOptions,
    },
    /// Start a full Team sprint with your delivery settings and the presets
    /// you saved for each role. A seat you name here takes that instead: a
    /// preset (quick, medium, big) or a model, like "opus high"
    Sprint {
        project: Uuid,
        /// A feature number like 42 or the exact chat command "sprint. feature 42. go"
        feature: String,
        /// Include the saved Live drive scenario
        #[arg(long)]
        live_drive: bool,
        /// Omit Live drive for this sprint
        #[arg(long, conflicts_with = "live_drive")]
        no_live_drive: bool,
        /// Repeat the same UUID only to recover this assignment's receipt
        #[arg(long)]
        request_id: Option<Uuid>,
        /// Leave this sprint's pull request for you to merge. By
        /// default each one merges when its checks pass.
        #[arg(long)]
        no_merge: bool,
        /// The preset or model for PLN
        #[arg(long, value_name = "PRESET|MODEL")]
        pln: Option<String>,
        /// The preset or model for DEV
        #[arg(long, value_name = "PRESET|MODEL")]
        dev: Option<String>,
        /// The preset or model for REV
        #[arg(long, value_name = "PRESET|MODEL")]
        rev: Option<String>,
    },
    /// Merge a pull request Subfloor opened once it is ready, or take that back
    Merge {
        project: Uuid,
        /// The pull request number, like 12 or #12
        pr: Option<String>,
        /// Take back merge authority until the merge starts
        #[arg(long, requires = "pr")]
        revoke: bool,
        /// After a merge, fast-forward a clean server checkout on the default branch
        #[arg(long, value_parser = ["on", "off"], conflicts_with_all = ["pr", "revoke"])]
        follow_checkout: Option<String>,
        /// Whether merging deploys this project to a server; publishing a
        /// release does not count. When on, a sprint leaves its merge to you
        #[arg(long, value_parser = ["on", "off"], conflicts_with_all = ["pr", "revoke", "follow_checkout"])]
        deploys: Option<String>,
    },
    /// Show, pause or allow merges of a sprint's approved pull requests
    Merges {
        run: Uuid,
        /// Stop merging this sprint's pull requests until you allow it again
        #[arg(long)]
        pause: bool,
        #[arg(long, conflicts_with = "pause")]
        allow: bool,
    },
    /// Chat with DevOps as the server owner, even before adding a project
    Ops(ops::Command),
    /// Inspect project assignments and manage shared dev machines as server owner
    #[command(subcommand)]
    Machine(fleet::Machine),
    /// Manage project dev environments, checks and add-ons
    #[command(subcommand)]
    Env(fleet::Env),
    /// Manage opted-in dependency maintenance as the server owner
    #[command(subcommand)]
    Maintenance(maintenance::Command),
    /// Inspect or edit a project's GitHub connection and optional CI policy
    Github(github::Settings),
    /// Pair this server with your Tailscale login and route HTTPS to it
    Tailnet(tailnet::Command),
    /// A project's test files: inputs its tests need that stay outside Git
    #[command(subcommand)]
    TestFiles(test_files::Command),
    /// Keep provider tokens and other secrets sealed on this server (owner only)
    #[command(subcommand)]
    Vault(vault::Command),
    /// Research a question on the web and print the sourced report, or
    /// manage research runs, leads and the web setting
    Research(research::Command),
    /// Preview local integration, dev checks and operator decisions for an approved run
    Acceptance {
        run: Uuid,
        #[command(subcommand)]
        command: Option<acceptance::Command>,
    },
    /// Inspect the last private PR receipt for an approved Git handoff
    Pr {
        run: Uuid,
        /// Read this GitHub PR now and replace or refresh the receipt
        #[arg(long, conflicts_with = "open")]
        check: Option<i32>,
        /// Push the approved tree to a new sf/ branch and open a draft PR
        #[arg(long)]
        open: bool,
        /// Show what the server last read of the PR it opened: checks,
        /// draft or ready, merged or closed, and recent changes
        #[arg(long, conflicts_with_all = ["check", "open", "check_now"])]
        watch: bool,
        /// Read the PR the server opened now, also after GitHub access was lost
        #[arg(long, conflicts_with_all = ["check", "open"])]
        check_now: bool,
    },
    /// Open an existing repository with the team size set for new projects
    Add {
        path: std::path::PathBuf,
        /// Create a new repository. The folder must not exist yet.
        #[arg(long)]
        create: bool,
        #[arg(long, default_value = "")]
        verify: String,
    },
    /// Preview a v1 export for a project, then import it with --confirm.
    /// A newer export of the same v1 project adds and updates records
    ImportV1(legacy::Command),
    /// Remove the decisions a v1 import brought that nobody touched in Next: a preview first
    ClearV1Decisions(legacy::Clear),
    /// Remove every flag a v1 import brought, open and resolved, but for --keep: a preview first
    ClearV1Flags(legacy::ClearFlags),
    /// Import a project's benchmarks
    #[command(subcommand)]
    Benchmarks(benchmarks::Command),
    /// Show active decisions, conversations and sprint results
    Show {
        project: Uuid,
        #[arg(long)]
        conversation: Option<Uuid>,
    },
    /// Ask the project's Admin about its environment or authorize setup
    Admin {
        project: Uuid,
        prompt: String,
        /// Accepted from older scripts: ADM can always act for a project admin
        #[arg(long)]
        manage: bool,
        /// Continue a private ADM conversation
        #[arg(long)]
        conversation: Option<Uuid>,
        #[command(flatten)]
        options: RunOptions,
    },
    /// Submit an assignment. Return IDs immediately
    Run {
        project: Uuid,
        kind: Kind,
        prompt: String,
        #[arg(long)]
        conversation: Option<Uuid>,
        /// New chats default to DEV. Only DEV can build or sprint.
        #[arg(long, value_parser=["DEV","ADM","REV","PLN"], conflicts_with = "conversation")]
        role: Option<String>,
        /// Confirm saved DEV presets this turn may ask for advice, e.g. quick,medium
        #[arg(long, value_delimiter=',', value_parser=["quick","medium","big"])]
        consult: Vec<String>,
        /// Link a new chat to a feature number or UUID and its active specs
        #[arg(long)]
        feature: Option<String>,
        #[command(flatten)]
        handoff: Box<Handoff>,
        #[command(flatten)]
        options: RunOptions,
    },
    /// Stop the selected queued or running turn
    Cancel { run: Uuid },
    /// Pause a sprint or a mini-sprint: a running step finishes, the next one waits
    Pause {
        run: Uuid,
        /// One unit of a sprint whose units run side by side
        #[arg(long, value_parser=clap::value_parser!(u8).range(1..=10))]
        unit: Option<u8>,
    },
    /// Let paused work go on
    Resume {
        run: Uuid,
        /// One unit of a sprint whose units run side by side
        #[arg(long, value_parser=clap::value_parser!(u8).range(1..=10))]
        unit: Option<u8>,
    },
    /// Pick the model for a seat of a running or paused sprint, from its next step on
    Route {
        run: Uuid,
        #[arg(long, value_parser=["PLN","DEV","REV"])]
        role: String,
        /// One DEV work unit only
        #[arg(long, value_parser=clap::value_parser!(u8).range(1..=10))]
        unit: Option<u8>,
        /// OpenCode takes DEV only
        #[arg(long, value_parser=["claude","codex","opencode"])]
        provider: String,
        /// A model ID that `sf models` lists for this provider
        #[arg(long)]
        model: String,
        #[arg(long)]
        effort: Option<String>,
        /// Stop the seat's running step and continue it on this model
        #[arg(long)]
        now: bool,
    },
    /// Answer a step paused at a usage limit: continue with a model, or wait for the reset
    Limit {
        run: Uuid,
        #[arg(value_parser=["continue","wait"])]
        choice: String,
        #[arg(long, value_parser=["claude","codex","opencode"], required_if_eq("choice","continue"))]
        provider: Option<String>,
        #[arg(long, required_if_eq("choice", "continue"))]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
    },
    /// List what your agents ask across projects, and commands that wait for you
    Questions {
        /// Print the API response as JSON
        #[arg(long)]
        json: bool,
    },
    /// Answer a question, hand it back to the agent or put it off
    Answer(questions::Answer),
    /// Allow a command that waits for you
    Allow {
        run: Uuid,
        /// The command's ID from questions
        id: Uuid,
        /// Also allow this command from now on, where that is offered
        #[arg(long)]
        always: bool,
    },
    /// Deny a command that waits for you
    Deny { run: Uuid, id: Uuid },
    /// Send an update to the currently running agent
    Steer {
        run: Uuid,
        body: String,
        #[arg(long)]
        id: Option<Uuid>,
        /// Expected DEV round, required from the second repair on
        #[arg(long,value_parser=clap::value_parser!(u8).range(1..))]
        round: Option<u8>,
        /// Expected PLN unit number, required while editing a multi-unit sprint
        #[arg(long,value_parser=clap::value_parser!(u8).range(1..=10))]
        unit: Option<u8>,
    },
    /// Record a project decision of your own, in force at once
    Decide {
        project: Uuid,
        body: String,
        #[arg(long)]
        supersedes: Option<Uuid>,
    },
    /// Send the fixture cases for decisions and preferences to Jev with the
    /// key this server holds, and print how each answer is read (server owner).
    /// Without --yes it only says how many requests that is
    JevCases {
        /// Send the requests
        #[arg(long)]
        yes: bool,
    },
    /// Invite a trusted operator, change their project role or revoke access
    Member {
        project: Uuid,
        login: String,
        #[arg(value_parser=["admin","user","remove"])]
        role: String,
    },
    /// Write a candidate Git patch to stdout
    Patch {
        run: Uuid,
        /// Download a specific saved candidate (default latest)
        #[arg(long,value_parser=clap::value_parser!(u8).range(1..))]
        round: Option<u8>,
    },
    /// Save a private Git bundle of the final approved change
    Bundle {
        run: Uuid,
        /// New file. Existing files are never replaced.
        #[arg(long)]
        output: std::path::PathBuf,
    },
    /// Save a concluded sprint's private HTML report, including unexpired proof
    Report {
        run: Uuid,
        /// New file for this offline copy. Keep it private.
        #[arg(long)]
        output: std::path::PathBuf,
    },
}
#[derive(Subcommand)]
enum HarnessAction {
    /// Check the installed version and CLI capabilities when idle
    Check(HarnessRequest),
    /// Request one native update when idle. Close external clients first
    Update(HarnessRequest),
    /// Cancel a pending request
    Cancel(HarnessRequest),
}

#[derive(clap::Args)]
struct HarnessRequest {
    #[arg(value_parser = ["codex", "claude"])]
    provider: String,
    /// Revision from harness-updates. Keep the same value to retry a request
    #[arg(long)]
    revision: String,
}

#[derive(clap::Args)]
struct Handoff {
    /// Authorize independent REV on Build or Sprint, including shared low-priority flags
    #[arg(long)]
    review: bool,
    /// Run the saved interaction on dev. Includes independent review
    #[arg(long)]
    live_drive: bool,
    /// Automatic repair: 1 (default) repairs while REV requests changes, asking you after every few rounds; 0 stops at the first request
    #[arg(long,value_parser=clap::value_parser!(u8).range(0..=1))]
    repairs: Option<u8>,
    /// REV preset, defaults to medium
    #[arg(long,value_parser=["question","quick","medium","big"])]
    review_workload: Option<String>,
    /// Pin the REV provider, bypassing preset fallback
    #[arg(long,value_parser=["codex","claude"])]
    review_provider: Option<String>,
    #[arg(long)]
    review_model: Option<String>,
    #[arg(long)]
    review_effort: Option<String>,
    /// Full Team sprint, including REV and PLN feasibility, conclusion and shared docs
    #[arg(long)]
    plan: bool,
    /// Allow PLN to divide the sprint into at most this many DEV units (default 1)
    #[arg(long, requires="plan",value_parser=clap::value_parser!(u8).range(1..=10))]
    max_units: Option<u8>,
    /// PLN preset, defaults to big
    #[arg(long,requires="plan",value_parser=["question","quick","medium","big"])]
    plan_workload: Option<String>,
    #[arg(long,requires="plan",value_parser=["codex","claude"])]
    plan_provider: Option<String>,
    #[arg(long, requires = "plan")]
    plan_model: Option<String>,
    #[arg(long, requires = "plan")]
    plan_effort: Option<String>,
}
/// Solo: PLN 1, DEV 1, REV 1. Small team: PLN 1, DEV 2, REV 1.
/// Large team: PLN 2, DEV 4, REV 3.
#[derive(Clone, Copy, ValueEnum, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum TeamMode {
    Solo,
    Small,
    Large,
}
#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Ask,
    Build,
    Sprint,
}
#[derive(clap::Args, Default)]
struct RunOptions {
    /// Reuse this UUID only to retry the same assignment. Generated if omitted.
    #[arg(long)]
    request_id: Option<Uuid>,
    /// Project preset. Defaults to question for ask, medium for build, big for sprint
    #[arg(long, value_parser=["question","quick","medium","big"])]
    workload: Option<String>,
    /// Pin the provider for this chat, bypassing automatic fallback
    #[arg(long, value_parser=["codex","claude","opencode"])]
    provider: Option<String>,
    /// OpenCode requires an allowed provider/model ID
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    effort: Option<String>,
}

// The launcher verifies the trial under the lifecycle lock, then releases
// it during prompts. Recheck that exact process before each connection.
fn trial_guard() -> Result<Option<std::fs::File>> {
    if std::env::var_os("SF_TRIAL_CLI").is_none() {
        return Ok(None);
    }
    let state = std::fs::File::open(std::env::var_os("SF_STATE").context("Missing trial state")?)?;
    state.lock_shared()?;
    if !std::path::Path::new("/proc/self/fd/8/exe").is_file() {
        bail!("The trial stopped. Check trial status before retrying.");
    }
    Ok(Some(state))
}

async fn send(req: RequestBuilder) -> Result<Response> {
    let _guard = trial_guard()?;
    Ok(req.send().await?)
}

async fn request(req: RequestBuilder) -> Result<Response> {
    let res = send(req).await.context("Check scripts/subfloor status")?;
    let status = res.status();
    if !status.is_success() {
        bail!("{status} {}", res.text().await?)
    }
    Ok(res)
}

fn save(output: std::path::PathBuf, data: &[u8], kind: &str) -> Result<()> {
    use std::{io::Write, os::unix::fs::PermissionsExt};
    let path = std::path::absolute(output)?;
    let mut file = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o600))
        .tempfile_in(path.parent().context("Expected a file")?)?;
    file.write_all(data)?;
    file.persist_noclobber(&path)?;
    println!("Saved private {kind} to {}", path.display());
    Ok(())
}

#[derive(Clone, Deserialize)]
struct Turn {
    id: Uuid,
    request_id: Option<Uuid>,
    workload: Option<String>,
    /// REV drove a release in this turn. The chat goes on from the one before.
    #[serde(default)]
    live_drive: bool,
}

#[derive(Deserialize)]
struct Chat {
    conversation_id: Option<Uuid>,
    runs: Vec<Turn>,
}

// A retry must inherit the same workload and continue_from anchor, even
// if the submitted turn has finished and the chat has since moved on.
async fn predecessor(
    client: &Client,
    base: &str,
    project: Uuid,
    cid: Uuid,
    request_id: Option<Uuid>,
) -> Result<Option<Turn>> {
    let chat = request(client.get(format!("{base}/state?project={project}&conversation={cid}")))
        .await?
        .json::<Chat>()
        .await?;
    if chat.conversation_id != Some(cid) {
        bail!("Conversation unavailable on this project.");
    }
    let mut runs = chat.runs;
    let Some(key) = request_id else {
        return Ok(runs.into_iter().rfind(|r| !r.live_drive));
    };
    let latest = runs.iter().rfind(|r| !r.live_drive).cloned();
    loop {
        let found = runs.iter().position(|r| r.request_id == Some(key));
        if let Some(position) = found
            && position > 0
        {
            return Ok(Some(runs.swap_remove(position - 1)));
        }
        if runs.len() < 50 {
            return Ok(if found.is_some() { None } else { latest });
        }
        let before = runs[0].id;
        runs = request(client.get(format!("{base}/conversations/{cid}/turns?before={before}")))
            .await?
            .json()
            .await?;
        if found.is_some() {
            return Ok(runs.pop());
        }
    }
}

impl RunOptions {
    fn submit(
        &self,
        client: &Client,
        base: &str,
        project: Uuid,
        mut body: Value,
    ) -> RequestBuilder {
        let id = self.request_id.unwrap_or_else(Uuid::new_v4);
        body["request_id"] = json!(id);
        eprintln!("If the reply is lost, repeat this command with --request-id {id}");
        client
            .post(format!("{base}/projects/{project}/runs"))
            .header("x-subfloor-references", "1")
            .json(&body)
    }

    async fn selection(
        &self,
        client: &Client,
        base: &str,
        project: Uuid,
        kind: Kind,
        conversation: Option<Uuid>,
    ) -> Result<Value> {
        if self.provider.as_deref() == Some("opencode") && self.model.is_none() {
            bail!("OpenCode requires --model provider/model.");
        }
        let mut workload = self.workload.clone();
        if workload.is_none()
            && let Some(cid) = conversation
            && let Some(last) = predecessor(client, base, project, cid, self.request_id).await?
            && let Some(key) = last.workload
        {
            if self.provider.is_none() && self.model.is_none() && self.effort.is_none() {
                // Same optimistic concurrency check as the chat composer.
                return Ok(json!({"workload": key, "continue_from": last.id}));
            }
            workload = Some(key);
        }
        let key = workload.as_deref().unwrap_or(match kind {
            Kind::Ask => "question",
            Kind::Build => "medium",
            Kind::Sprint => "big",
        });
        Ok(json!({"workload":key,"provider":self.provider,"model":self.model,"effort":self.effort}))
    }
}

fn reference_label(item: &Value, label: &str) -> Option<String> {
    let number = item["number"].as_u64()?;
    // Work says itself what it is called: a quick fix or a mini-sprint.
    let label = item["label"].as_str().unwrap_or(label);
    let name = labels::single_line(item["title"].as_str()?);
    Some(format!("{label} #{number} · {name}"))
}

// Keep references on stderr so receipts remain usable in scripts.
fn show_references(receipt: &mut Value, kind: &str) {
    let Some(fields) = receipt.as_object_mut() else {
        return;
    };
    for (key, label) in [
        ("work_ref", kind),
        ("feature_ref", "Feature"),
        ("unit_ref", "DEV unit"),
    ] {
        if let Some(item) = fields.remove(key)
            && let Some(line) = reference_label(&item, label)
        {
            eprintln!("{line}");
        }
    }
}

/// The owner's token from this server's state folder. Without one, as in an
/// agent's shell, the server answers only that it is up.
fn owner() -> reqwest::header::HeaderMap {
    use std::path::PathBuf;
    let dir = |key: &str| {
        std::env::var_os(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let state = dir("SF_STATE").or_else(|| {
        dir("XDG_STATE_HOME")
            .or_else(|| dir("HOME").map(|h| h.join(".local/state")))
            .map(|d| d.join("subfloor-next"))
    });
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(token) = state.and_then(|s| std::fs::read_to_string(s.join("owner/token")).ok())
        && let Ok(mut value) =
            reqwest::header::HeaderValue::from_str(&format!("Bearer {}", token.trim()))
    {
        value.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, value);
    }
    headers
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    if let Action::Docs { list, topic } = args.command {
        if list {
            for section in &docs::GUIDES.sections {
                println!("{}", section.link);
            }
        } else {
            let query = if topic.is_empty() {
                println!(
                    "Search with sf docs \"live drive\" or browse sections with sf docs --list.\n"
                );
                "workspace#start-the-server-and-connect-an-account".to_owned()
            } else {
                topic.join(" ")
            };
            println!("{}", docs::lookup(&query).map_err(anyhow::Error::msg)?);
        }
        return Ok(());
    }
    let base = format!("http://127.0.0.1:{}/api", args.port);
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .default_headers(owner())
        .timeout(Duration::from_secs(30))
        .build()?;
    let list = matches!(&args.command, Action::Projects);
    let patch = matches!(&args.command, Action::Patch { .. });
    let receipt_kind = match &args.command {
        Action::Build { .. }
        | Action::Run {
            kind: Kind::Build, ..
        } => Some("Quick fix"),
        Action::Sprint { .. }
        | Action::Run {
            kind: Kind::Sprint, ..
        } => Some("Sprint"),
        Action::Admin { .. } | Action::Run { .. } => Some("Ask"),
        Action::Steer { .. } => Some("DEV unit"),
        _ => None,
    };
    let req = match args.command {
        Action::Docs { .. } => unreachable!(),
        Action::Diagnostics(command) => return command.execute(&client, &base).await,
        Action::Status => client.get(format!("{base}/status")),
        Action::Disk { project } => client
            .post(format!("{base}/outputs/disk"))
            .json(&json!({"project_id":project})),
        Action::HarnessUpdates { action } => {
            let url = format!("{base}/harness-updates");
            if let Some(action) = action {
                let (name, req) = match action {
                    HarnessAction::Check(req) => ("check", req),
                    HarnessAction::Update(req) => ("update", req),
                    HarnessAction::Cancel(req) => ("cancel", req),
                };
                client.post(url).json(&json!({
                    "action":name,"provider":req.provider,"revision":req.revision
                }))
            } else {
                client.get(url)
            }
        }
        Action::Timing { project } => client.get(format!("{base}/projects/{project}/timing")),
        Action::Usage { refresh } => {
            if refresh {
                request(
                    client
                        .post(format!("{base}/models/refresh"))
                        .json(&json!({})),
                )
                .await?;
            }
            client.get(format!("{base}/models"))
        }
        Action::Models => client.get(format!("{base}/models/available")),
        Action::Profile { login } => client
            .post(format!("{base}/connections/profile"))
            .json(&json!({"login":login})),
        Action::Projects => client.get(format!("{base}/state")),
        Action::Team { project, mode } => {
            let url = format!("{base}/projects/{project}/team");
            match mode {
                Some(mode) => client.post(url).json(&json!({"mode":mode})),
                None => client.get(url),
            }
        }
        Action::Features { project } => {
            let cards = sprint::features(&client, &base, project).await?;
            println!("{}", serde_json::to_string_pretty(&cards)?);
            return Ok(());
        }
        Action::Build {
            project,
            prompt,
            options,
        } => {
            if options.workload.as_deref() == Some("question") {
                bail!("Choose quick, medium or big for a Build.");
            }
            let selection = options
                .selection(&client, &base, project, Kind::Build, None)
                .await?;
            options.submit(
                &client,
                &base,
                project,
                json!({"kind":"build","role":"DEV","prompt":prompt,"selection":selection,
                       "launch":{"use_current":true}}),
            )
        }
        Action::Sprint {
            project,
            feature,
            live_drive,
            no_live_drive,
            request_id,
            no_merge,
            pln,
            dev,
            rev,
        } => {
            let seats: serde_json::Map<_, _> = [("PLN", pln), ("DEV", dev), ("REV", rev)]
                .into_iter()
                .filter_map(|(role, named)| Some((role.to_owned(), json!(named?))))
                .collect();
            let (number, instruction) = sprint::parse(&feature)?;
            let flag = (live_drive || no_live_drive).then_some(live_drive);
            if instruction.is_some() && flag.is_some() && instruction != flag {
                bail!("Choose one Live drive instruction for this sprint.");
            }
            RunOptions {
                request_id,
                ..Default::default()
            }
            .submit(
                &client,
                &base,
                project,
                json!({"kind":"sprint","role":"DEV","prompt":"",
                    "launch":{"use_current":true,"drive":flag.or(instruction),"seats":seats},
                    "sprint_go":{"number":number,"use_current":true},
                    "merge_approved":no_merge.then_some(false)}),
            )
        }
        Action::Merge {
            project,
            pr,
            revoke,
            follow_checkout,
            deploys,
        } => match (pr, follow_checkout, deploys) {
            (Some(pr), ..) => {
                let digits = pr.strip_prefix('#').unwrap_or(&pr);
                ensure!(
                    !digits.is_empty()
                        && !digits.starts_with('0')
                        && digits.bytes().all(|c| c.is_ascii_digit()),
                    "Use a pull request number like 12 or #12."
                );
                let number: i32 = digits.parse().context("Use a pull request number like 12.")?;
                let url = format!("{base}/projects/{project}/pull-requests/{number}/merge");
                if revoke {
                    client.post(format!("{url}/revoke")).json(&json!({}))
                } else {
                    client
                        .post(url)
                        .json(&json!({"via":"cli","request_id":Uuid::new_v4()}))
                }
            }
            (None, Some(follow), _) => client
                .post(format!("{base}/projects/{project}/merge-settings"))
                .json(&json!({"follow_checkout": follow == "on"})),
            (None, None, Some(deploys)) => client
                .post(format!("{base}/projects/{project}/merge-settings"))
                .json(&json!({"merge_deploys": deploys == "on"})),
            (None, None, None) => {
                client.get(format!("{base}/projects/{project}/merge-settings"))
            }
        },
        Action::Merges { run, pause, allow } => {
            let url = format!("{base}/runs/{run}/merges");
            if pause || allow {
                client.post(url).json(&json!({"allow": allow}))
            } else {
                client.get(url)
            }
        }
        Action::Ops(command) => command.build(&client, &base),
        Action::Machine(command) => command.build(&client, &base).await?,
        Action::Env(command) => command.build(&client, &base).await?,
        Action::Maintenance(command) => return command.execute(&client, &base).await,
        Action::Github(command) => command.build(&client, &base).await?,
        Action::Tailnet(command) => {
            // One line, and an exit code that says what to do: see tailnet::code.
            if let Err(error) = command.execute(&client, &base).await {
                eprintln!("Error: {error:#}");
                std::process::exit(tailnet::code(&error));
            }
            return Ok(());
        }
        Action::Vault(command) => return command.execute(&client, &base).await,
        Action::TestFiles(command) => return command.execute(&client, &base).await,
        Action::ImportV1(command) => return command.execute(&client, &base).await,
        Action::ClearV1Decisions(command) => return command.execute(&client, &base).await,
        Action::ClearV1Flags(command) => return command.execute(&client, &base).await,
        Action::Benchmarks(command) => return command.execute(&client, &base).await,
        Action::Research(command) => return command.execute(&client, &base).await,
        Action::Acceptance { run, command } => acceptance::build(&client, &base, run, command),
        Action::Pr { run, open: true, .. } => {
            // The push itself may take up to three minutes.
            client
                .post(format!("{base}/runs/{run}/github/open"))
                .timeout(Duration::from_secs(240))
                .json(&json!({}))
        }
        Action::Pr { run, watch: true, .. } => client.get(format!("{base}/runs/{run}/github/watch")),
        Action::Pr {
            run,
            check_now: true,
            ..
        } => client
            .post(format!("{base}/runs/{run}/github/watch"))
            .timeout(Duration::from_secs(90))
            .json(&json!({})),
        Action::Pr { run, check, .. } => github::pull(&client, &base, run, check).await?,
        Action::Add {
            path,
            verify,
            create,
        } => client
            .post(format!("{base}/projects"))
            .json(&json!({"path":std::path::absolute(path)?,"verify":verify,"create":create})),
        Action::Show {
            project,
            conversation,
        } => {
            let mut url = format!("{base}/state?project={project}");
            if let Some(id) = conversation {
                url += &format!("&conversation={id}")
            }
            client.get(url)
        }
        Action::Admin {
            project,
            prompt,
            manage,
            conversation,
            options,
        } => {
            let selection = options
                .selection(&client, &base, project, Kind::Ask, conversation)
                .await?;
            options.submit(
                &client,
                &base,
                project,
                json!({"prompt":prompt,"kind":"ask","role":"ADM","selection":selection,
                       "setup":manage,"conversation_id":conversation}),
            )
        }
        Action::Run {
            project,
            kind,
            prompt,
            conversation,
            role,
            consult,
            feature,
            handoff: h,
            options,
        } => {
            let feature = match feature {
                Some(input) => Some(sprint::resolve(&client, &base, project, &input).await?),
                None => None,
            };
            let review = h.review || h.plan || h.live_drive;
            if !review
                && (h.repairs.is_some()
                    || h.review_workload.is_some()
                    || h.review_model.is_some()
                    || h.review_provider.is_some()
                    || h.review_effort.is_some())
            {
                bail!("Choose --review, --plan or --live-drive before setting review options.");
            }
            let reviewer = review.then(|| {
                json!({"workload":h.review_workload.as_deref().unwrap_or("medium"),
                "provider":h.review_provider,"model":h.review_model,"effort":h.review_effort})
            });
            let planner = h.plan.then(|| {
                json!({"workload":h.plan_workload.as_deref().unwrap_or("big"),
                "provider":h.plan_provider,"model":h.plan_model,"effort":h.plan_effort})
            });
            let selection = options
                .selection(&client, &base, project, kind, conversation)
                .await?;
            let choices =
                helpers::confirm(&client, &base, project, kind, &consult).await?;
            options.submit(&client, &base, project,
                json!({"kind":kind.to_possible_value().unwrap().get_name(),"prompt":prompt,
                    "conversation_id":conversation,"role":role,"selection":selection,"mixed_helpers":choices,
                    "feature_id":feature,"reviewer":reviewer,"planner":planner,"repairs":h.repairs,"max_units":h.max_units,"live_drive":h.live_drive}))
        }
        Action::Cancel { run } => client
            .post(format!("{base}/runs/{run}/cancel"))
            .json(&json!({})),
        Action::Pause { run, unit } => client
            .post(format!("{base}/runs/{run}/hold"))
            .json(&json!({"paused":true,"unit":unit})),
        Action::Resume { run, unit } => client
            .post(format!("{base}/runs/{run}/hold"))
            .json(&json!({"paused":false,"unit":unit})),
        Action::Route {
            run,
            role,
            unit,
            provider,
            model,
            effort,
            now,
        } => client.post(format!("{base}/runs/{run}/route")).json(
            &json!({"role":role,"unit":unit,"provider":provider,"model":model,"effort":effort,"now":now}),
        ),
        Action::Limit {
            run,
            choice,
            provider,
            model,
            effort,
        } => client.post(format!("{base}/runs/{run}/limit")).json(&match provider {
            Some(provider) => json!({"choice":choice,
                "pick":{"provider":provider,"model":model,"effort":effort}}),
            None => json!({"choice":choice}),
        }),
        Action::Questions { json } => return questions::list(&client, &base, json).await,
        Action::Answer(answer) => return answer.submit(&client, &base).await,
        Action::Allow { run, id, always } => {
            let choice = if always { "always" } else { "allow" };
            return questions::decide(&client, &base, run, id, choice).await;
        }
        Action::Deny { run, id } => {
            return questions::decide(&client, &base, run, id, "deny").await;
        }
        Action::Steer {
            run,
            body,
            id,
            round,
            unit,
        } => client
            .post(format!("{base}/runs/{run}/steer"))
            .header("x-subfloor-references", "1")
            .json(&json!({"body":body,"id":id.unwrap_or_else(Uuid::new_v4),"round":round,"unit":unit})),
        Action::Decide {
            project,
            body,
            supersedes,
        } => client
            .post(format!("{base}/projects/{project}/decisions"))
            .json(&json!({"body":body,"supersedes":supersedes})),
        Action::JevCases { yes } => {
            let asked = client
                .post(format!("{base}/server/decisions/cases"))
                .timeout(Duration::from_secs(900))
                .json(&json!({"yes":yes}));
            let answer = request(asked).await?.json::<Value>().await?;
            let requests = &answer["requests"];
            if answer["sent"] != true {
                println!(
                    "This sends {requests} requests to Jev with the key this server holds. They hold fixture text only. Nothing was sent. Run it again with --yes to send them."
                );
                return Ok(());
            }
            print!("{}", answer["table"].as_str().unwrap_or_default());
            println!("\n{} of {requests} requests read as expected.", answer["as_expected"]);
            return Ok(());
        }
        Action::Member {
            project,
            login,
            role,
        } => client
            .post(format!("{base}/projects/{project}/members"))
            .json(&json!({"login":login,"role":role})),
        Action::Patch { run, round } => client
            .get(format!("{base}/runs/{run}/patch"))
            .query(&[("round", round)]),
        Action::Bundle { run, output } => {
            let response = request(client.get(format!("{base}/runs/{run}/bundle")))
                .await
                .context("Git export requires your own run with a final approved patch.")?;
            if response
                .content_length()
                .is_none_or(|size| size > 16 * 1024 * 1024)
            {
                bail!("Missing or oversized Git bundle.");
            }
            let bundle = response.bytes().await?;
            if !bundle.starts_with(b"# v2 git bundle\n")
                && !bundle.starts_with(b"# v3 git bundle\n")
            {
                bail!("The server did not return a Git bundle.");
            }
            return save(output, &bundle, "Git bundle");
        }
        Action::Report { run, output } => {
            let report = request(client.get(format!("{base}/runs/{run}/report?download=true")))
                .await?
                .bytes()
                .await?;
            return save(output, &report, "report");
        }
    };
    let res = request(req).await?;
    if patch {
        print!("{}", res.text().await?);
        return Ok(());
    }
    let mut v = res.json::<Value>().await?;
    if let Some(kind) = receipt_kind {
        show_references(&mut v, kind);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(if list { &v["projects"] } else { &v })?
    );
    Ok(())
}
