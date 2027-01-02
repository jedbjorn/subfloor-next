//! Typed commands for the same project and owner endpoints as Admin.
use super::{
    Client, Context, Deserialize, RequestBuilder, Result, Subcommand, Uuid, json, request,
};
use clap::Args;

#[derive(Args)]
pub struct MachineRef {
    machine: Uuid,
    /// Connection revision from machine list
    #[arg(long)]
    revision: i64,
}

#[derive(Args)]
pub struct Maintenance {
    #[command(flatten)]
    target: MachineRef,
    /// Separate pause_revision from machine list
    #[arg(long)]
    pause_revision: i64,
}

#[derive(Subcommand)]
pub enum Machine {
    /// Show connections, assignments, pending dev requests and matching machines
    List,
    /// Offer an additional target. Existing work and the active target stay unchanged
    Offer {
        project: Uuid,
        #[command(flatten)]
        edit: Maintenance,
        /// Revision of the pending request in machine list
        #[arg(long)]
        request_revision: i64,
        /// Setup advice shared with project admins
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Explain to project admins why a machine cannot be offered yet
    Block {
        project: Uuid,
        #[arg(long)]
        request_revision: i64,
        #[arg(long)]
        note: String,
    },
    /// List tag:sf-test devices visible to the server, and production devices as such
    Devices,
    /// Refresh the availability and runner observation
    Check { machine: Uuid },
    /// Pause new Builds and Sprints. Accepted work continues
    Pause {
        #[command(flatten)]
        edit: Maintenance,
        /// One line for admins of all attached projects (up to 200 characters)
        #[arg(long)]
        note: Option<String>,
    },
    /// Clear the maintenance note and allow new Builds and Sprints
    Resume(Maintenance),
    /// Edit a shared connection. Omitted values stay as saved
    Edit {
        #[command(flatten)]
        target: MachineRef,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, value_parser = ["linux", "windows", "macos"])]
        platform: Option<String>,
        /// The device's Tailscale name or tailnet IP
        #[arg(long)]
        address: Option<String>,
        /// SSH alias or an empty string to remove it
        #[arg(long)]
        runner: Option<String>,
    },
    /// Forget a remote machine after every project has detached
    Forget(MachineRef),
}

#[derive(Deserialize)]
struct Inventory {
    machines: Vec<Connection>,
}

#[derive(Deserialize)]
struct Connection {
    id: Uuid,
    name: String,
    platform: String,
    address: String,
    runner: String,
}

impl Machine {
    pub async fn build(self, client: &Client, base: &str) -> Result<RequestBuilder> {
        let url = format!("{base}/machines");
        let pause = |edit: Maintenance, paused: bool, note: String| {
            let MachineRef { machine, revision } = edit.target;
            client.post(format!("{url}/{machine}/pause")).json(&json!({
                "revision":revision, "pause_revision":edit.pause_revision,
                "paused":paused, "pause_note":note
            }))
        };
        Ok(match self {
            Self::List => client.get(url),
            Self::Offer {
                project,
                edit,
                request_revision,
                note,
            } => {
                let MachineRef { machine, revision } = edit.target;
                client.post(request_url(base, project)).json(&json!({
                    "action":"offer","revision":request_revision,"id":machine,
                    "machine_revision":revision,"pause_revision":edit.pause_revision,"note":note
                }))
            }
            Self::Block {
                project,
                request_revision,
                note,
            } => client
                .post(request_url(base, project))
                .json(&json!({"action":"block","revision":request_revision,"note":note})),
            Self::Devices => client.get(format!("{base}/connections/devices")),
            Self::Check { machine } => client
                .post(format!("{url}/{machine}/check"))
                .json(&json!({})),
            Self::Pause { edit, note } => pause(edit, true, note.unwrap_or_default()),
            Self::Resume(edit) => pause(edit, false, String::new()),
            Self::Forget(MachineRef { machine, revision }) => client
                .post(format!("{url}/{machine}"))
                .json(&json!({"revision":revision,"remove":true})),
            Self::Edit {
                target,
                name,
                platform,
                address,
                runner,
            } => {
                let MachineRef { machine, revision } = target;
                let saved = request(client.get(&url))
                    .await?
                    .json::<Inventory>()
                    .await?
                    .machines
                    .into_iter()
                    .find(|m| m.id == machine)
                    .context("Machine unavailable. Refresh with machine list.")?;
                client.post(format!("{url}/{machine}")).json(&json!({
                    "revision":revision, "registration":{
                        "name":name.unwrap_or(saved.name), "kind":"tailscale",
                        "platform":platform.unwrap_or(saved.platform), "address":address.unwrap_or(saved.address),
                        "runner":runner.unwrap_or(saved.runner)
                    }
                }))
            }
        })
    }
}

#[derive(Args)]
pub struct EnvironmentRef {
    project: Uuid,
    machine: Uuid,
    /// For detach and test, use the environment's settings_revision from env list
    #[arg(long)]
    revision: Option<i64>,
}

#[derive(Args, Default)]
pub struct Settings {
    /// Saved check. Pass an empty string to clear
    #[arg(long)]
    verify: Option<String>,
    /// Replace additional checks in order. Repeat for up to 12 LABEL=SCRIPT pairs
    #[arg(long, value_name = "LABEL=SCRIPT")]
    check: Vec<String>,
    /// Remove all additional checks and keep the main saved check
    #[arg(long, conflicts_with = "check")]
    clear_checks: bool,
    /// Live drive script. Pass an empty string to clear
    #[arg(long)]
    live_drive: Option<String>,
    /// Replace the pack list. Repeat once for each required pack
    #[arg(long)]
    pack: Vec<String>,
    /// Remove all add-ons
    #[arg(long, conflicts_with = "pack")]
    clear_packs: bool,
    /// Keep a particular Revit year for this project, or pass an empty string to clear
    #[arg(long)]
    revit_year: Option<String>,
    /// Adopt the bundled version for one enabled add-on
    #[arg(long)]
    update_pack: Option<String>,
    /// Also use this environment for future Builds and Sprints
    #[arg(long)]
    activate: bool,
}

#[derive(Subcommand)]
pub enum Env {
    /// Show attached environments, settings, add-ons and the latest machine request
    List { project: Uuid },
    /// Ask for another dev target. Project admins and the server owner can read it
    Request {
        project: Uuid,
        /// Current request_revision from env list, even after cancellation
        #[arg(long)]
        revision: i64,
        /// vm asks for a VM, tailscale for any other machine. Both join the tailnet
        #[arg(long, value_parser = ["vm", "tailscale"])]
        kind: String,
        #[arg(long, value_parser = ["linux", "windows", "macos"])]
        platform: String,
        /// Repeat for each required pack including dependencies
        #[arg(long)]
        pack: Vec<String>,
        /// Extra setup in one line of up to 300 characters
        #[arg(long, default_value = "")]
        note: String,
    },
    /// Withdraw this project's pending machine request
    CancelRequest {
        project: Uuid,
        #[arg(long)]
        revision: i64,
    },
    /// Refresh the availability and runner observation
    Check { project: Uuid, machine: Uuid },
    /// Test one enabled add-on with the built-in disposable setup check
    Test {
        #[command(flatten)]
        target: EnvironmentRef,
        pack: String,
        #[arg(long)]
        machine_revision: i64,
    },
    /// Register and attach a new remote machine, a tailnet device, as server owner
    Register {
        project: Uuid,
        #[arg(long)]
        name: String,
        #[arg(long, value_parser = ["linux", "windows", "macos"])]
        platform: String,
        /// The device's Tailscale name or tailnet IP
        #[arg(long)]
        address: String,
        /// SSH alias for the paired runner
        #[arg(long, default_value = "")]
        runner: String,
    },
    /// Attach an existing machine as server owner
    Attach { project: Uuid, machine: Uuid },
    /// Keep project dev settings on a shared test machine. This leaves the active target unchanged
    PrepareDev { project: Uuid, machine: Uuid },
    /// Detach an inactive remote environment and discard its project settings
    Detach(EnvironmentRef),
    /// Change project settings. Omitted values stay as saved
    Configure {
        #[command(flatten)]
        target: EnvironmentRef,
        #[command(flatten)]
        settings: Settings,
    },
    /// Select this environment for dev with its saved settings
    Use(EnvironmentRef),
}

#[derive(Deserialize)]
struct Environments {
    environments: Vec<Saved>,
}

#[derive(Deserialize)]
struct Saved {
    id: Uuid,
    verify: String,
    named_checks: Option<Vec<serde_json::Value>>,
    live_drive: String,
    packs: Vec<String>,
}

fn request_url(base: &str, project: Uuid) -> String {
    format!("{base}/projects/{project}/environments/request")
}

impl Env {
    pub async fn build(self, client: &Client, base: &str) -> Result<RequestBuilder> {
        let url = |project: Uuid| format!("{base}/projects/{project}/environments");
        let (target, settings) = match self {
            Self::List { project } => return Ok(client.get(url(project))),
            Self::Request {
                project,
                revision,
                kind,
                platform,
                pack,
                note,
            } => {
                return Ok(client.post(request_url(base, project)).json(&json!({
                    "action":"request","revision":revision,"kind":kind,
                    "platform":platform,"packs":pack,"note":note
                })));
            }
            Self::CancelRequest { project, revision } => {
                return Ok(client
                    .post(request_url(base, project))
                    .json(&json!({"action":"cancel","revision":revision})));
            }
            Self::Check { project, machine } => {
                return Ok(client
                    .post(format!("{}/{machine}/check", url(project)))
                    .json(&json!({})));
            }
            Self::Test {
                target:
                    EnvironmentRef {
                        project,
                        machine,
                        revision,
                    },
                pack,
                machine_revision,
            } => {
                let revision = revision
                    .context("Use the environment's settings_revision from env list with --revision.")?;
                return Ok(client.post(format!("{}/{machine}/test", url(project)))
                    .timeout(std::time::Duration::from_secs(600))
                    .json(&json!({"pack":pack,"revision":revision,"machine_revision":machine_revision})));
            }
            Self::Register {
                project,
                name,
                platform,
                address,
                runner,
            } => return Ok(client.post(url(project)).json(&json!({
                "action":"register", "machine":{
                    "name":name,"kind":"tailscale","platform":platform,"address":address,"runner":runner
                }
            }))),
            Self::PrepareDev { project, machine } => {
                return Ok(client
                    .post(url(project))
                    .json(&json!({"action":"prepare_dev","id":machine})));
            }
            Self::Attach { project, machine } => {
                return Ok(client
                    .post(url(project))
                    .json(&json!({"action":"attach","id":machine})));
            }
            Self::Detach(EnvironmentRef {
                project,
                machine,
                revision,
            }) => {
                let revision = revision
                    .context("Use the environment's settings_revision from env list with --revision.")?;
                return Ok(client.post(url(project)).json(&json!({
                    "action":"detach","id":machine,"revision":revision
                })));
            }
            Self::Use(target) => (
                target,
                Settings {
                    activate: true,
                    ..Default::default()
                },
            ),
            Self::Configure { target, settings } => (target, settings),
        };
        // Copy omitted settings from the server. The last settings save wins.
        let url = url(target.project);
        let saved = request(client.get(&url))
            .await?
            .json::<Environments>()
            .await?
            .environments
            .into_iter()
            .find(|e| e.id == target.machine)
            .context("Environment unavailable. Refresh with env list.")?;
        let checks = if settings.check.is_empty() && !settings.clear_checks {
            saved.named_checks.unwrap_or_default()
        } else {
            saved
                .named_checks
                .context("Update the host before configuring additional checks.")?;
            settings
                .check
                .iter()
                .map(|pair| {
                    let (label, script) = pair
                        .split_once('=')
                        .context("Use --check 'LABEL=SCRIPT'.")?;
                    Ok(json!({"label":label,"script":script}))
                })
                .collect::<Result<Vec<_>>>()?
        };
        let packs = if settings.pack.is_empty() && !settings.clear_packs {
            saved.packs
        } else {
            settings.pack
        };
        Ok(client.post(url).json(&json!({
            "action":"configure","id":target.machine,
            "verify":settings.verify.unwrap_or(saved.verify),"named_checks":checks,
            "live_drive":settings.live_drive.unwrap_or(saved.live_drive),
            "packs":packs,"activate":settings.activate,
            "revit_year":settings.revit_year,"update_pack":settings.update_pack
        })))
    }
}
