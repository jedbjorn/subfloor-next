//! Dev machines and install packs. Every remote machine is a tailnet device
//! the host finds in its own Tailscale inventory. A remote check also needs a
//! server-registered SSH connection and a runner paired to the machine ID.
mod enroll;
#[cfg(test)]
pub(crate) mod recovery_tests;
mod retry;
mod tagged;
mod windows;
pub(crate) use enroll::{Target, approved, trusted_targets, withdrawn};

use super::{check_dev, checks, client::Fault, drive, git::Checkout, process};
use crate::{Api, App, bad, environments::boxes::{self, exclusion::{self, Work}}};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::timeout;
use uuid::Uuid;

/// A host check or Live drive in progress. One runs at a time per dev
/// machine (two drives on one machine would collide on ports), and at most
/// the server's check cap at once across the test machines. Local has its
/// own place beside them, so neither waits for the other. Turns, integration
/// checks and setup tests all take one; none takes a second while holding one.
pub(crate) struct Lease {
    _machine: tokio::sync::OwnedMutexGuard<()>,
    _slot: Option<tokio::sync::OwnedSemaphorePermit>,
}

type MachineLock = std::sync::Arc<tokio::sync::Mutex<()>>;
static MACHINES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<Uuid, MachineLock>>,
> = std::sync::LazyLock::new(Default::default);
static SLOTS: std::sync::LazyLock<std::sync::Arc<tokio::sync::Semaphore>> =
    std::sync::LazyLock::new(|| std::sync::Arc::new(tokio::sync::Semaphore::new(
        crate::scheduler::settings().checks,
    )));

fn machine_lock(machine: Uuid) -> MachineLock {
    MACHINES.lock().expect("machine leases").entry(machine).or_default().clone()
}

async fn try_lease(machine: Uuid, wait_for_slot: bool) -> Result<Lease> {
    let slot = if wait_for_slot {
        Some(SLOTS.clone().acquire_owned().await.expect("the check slots stay open"))
    } else {
        None
    };
    let held = machine_lock(machine).try_lock_owned()
        .map_err(|_| MachineBusy("A check is using this box."))?;
    Ok(Lease { _machine: held, _slot: slot })
}

/// Local checks and drives share this host slot.
pub(crate) async fn lease(machine: Uuid) -> Lease {
    let lock = machine_lock(machine);
    let held = lock.lock_owned().await;
    let slot = if machine == crate::environments::HERE {
        None
    } else {
        let slot = SLOTS.clone().acquire_owned().await;
        Some(slot.expect("the check slots stay open"))
    };
    Lease {
        _machine: held,
        _slot: slot,
    }
}

#[derive(Serialize)]
pub struct Pack {
    pub id: &'static str,
    pub version: u32,
    pub test: &'static str,
    name: &'static str,
    pub summary: &'static str,
    pub platforms: &'static [&'static str],
    pub requires: Option<&'static str>,
    pub setup: &'static str,
}

/// The first runner version without a clock of 15 minutes.
const STEP_LIMIT_RUNNER: (u64, u64, u64) = (1, 3, 0);
/// Nothing replaces a paired runner on its own. A pinned Linux install whose
/// copy differs from this server's refuses to run until the owner swaps it.
const MANUAL_RUNNER: &str = "subfloor-dev-runner";
pub(crate) const STALE_INSTALL: &str = "This machine's dev runner differs from this server's. Replace ~/.config/subfloor-next/bin/subfloor-dev-runner on the dev account with scripts/subfloor-dev-runner from this server's release package (mode 0700 on Unix), then check the machine.";

pub(crate) fn bundled_runner() -> &'static [u8] {
    enroll::RUNNER
}
const SHARED_SETUP: &str =
    "The shared runner is not ready. Test setup prepares and checks it on this guest.";

/// The machine check's line after the server replaced its own runner.
static REPLACED: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "Paired dev runner is online. The server replaced the runner it installed with its own version {}.",
        enroll::bundled_version()
    )
});

/// Whether a paired runner predates the per-step limit and stops each check
/// or Live drive after its own 15 minutes.
fn fifteen_minute_runner(version: &Value) -> bool {
    let parts: Option<Vec<u64>> = version
        .as_str()
        .map(|v| v.split('.').map(|n| n.parse().ok()).collect::<Option<_>>())
        .unwrap_or(None);
    match parts.as_deref() {
        Some([a, b, c]) => (*a, *b, *c) < STEP_LIMIT_RUNNER,
        _ => true,
    }
}

/// The one line an owner sees when an old runner's own limit ended a step.
fn old_runner_limit(version: &Value) -> String {
    format!(
        "The dev runner on this machine ({}) stops each check at 15 minutes. Replace subfloor-dev-runner on the dev account with this server's copy, then check the machine.",
        version.as_str().unwrap_or("an older version")
    )
}

const PACKS: &[Pack] = &[
    Pack {
        id: "windows",
        version: 2,
        test: "Check PowerShell and Git in a temporary Windows workspace, and report the installed desktop control.",
        name: "Windows",
        platforms: &["windows"],
        requires: None,
        summary: "PowerShell, Git and desktop control on Windows.",
        setup: "Pair a Windows dev runner with Git and PowerShell installed. Desktop control is installed by the host.",
    },
    Pack {
        id: "postgres",
        version: 1,
        test: "Create a private database, write and read a value, then stop the database.",
        name: "PostgreSQL",
        platforms: &["linux", "macos"],
        requires: None,
        summary: "PostgreSQL tools for a fresh database per check.",
        setup: "Make initdb, pg_ctl, createdb and psql available to the dev runner. The Subfloor database is never reused.",
    },
    Pack {
        id: "macos",
        version: 1,
        test: "Check Xcode command line tools on the paired Mac.",
        name: "macOS",
        platforms: &["macos"],
        requires: None,
        summary: "Xcode command line tools on a Mac.",
        setup: "Install Xcode command line tools on the paired Mac.",
    },
    Pack {
        id: "revit",
        version: 1,
        test: "Check installed Revit and .NET versions and validate a temporary add-in manifest. Sign-in and add-in loading require a separate check.",
        name: "Revit add-in",
        platforms: &["windows"],
        requires: Some("windows"),
        summary: "Revit and the .NET SDK on Windows.",
        setup: "Install the .NET SDK and the required Revit year in the default Autodesk directory. Check sign-in and add-in loading separately.",
    },
    Pack {
        id: "pm2",
        version: 1,
        test: "Start a temporary Node.js process, check its result and stop the private PM2 daemon.",
        name: "PM2",
        platforms: &["linux", "macos"],
        requires: None,
        summary: "Node.js and PM2 with a temporary home.",
        setup: "Install Node.js and pm2 on the dev target.",
    },
    Pack {
        id: "linux",
        version: 1,
        test: "Run a shell and check Git in an empty Linux workspace.",
        name: "Linux",
        platforms: &["linux"],
        requires: None,
        summary: "Git and a POSIX shell on Linux.",
        setup: "Install Git and a POSIX shell.",
    },
    Pack {
        id: "browser",
        version: 1,
        test: "Check that Chrome for Testing can run here: its system libraries on Linux, one blank page on Windows and macOS.",
        name: "Browser testing",
        platforms: &["linux", "windows", "macos"],
        requires: None,
        summary: "Playwright's pinned Chrome for Testing, prepared by the host. Checks get PLAYWRIGHT_BROWSERS_PATH and SF_CHROME.",
        setup: "Check the machine: the host prepares the pinned browsers. On Linux, the person installs Chrome's system libraries.",
    },
];

pub fn catalog() -> &'static [Pack] {
    PACKS
}

pub fn versions(packs: &[String]) -> Value {
    Value::Object(
        PACKS
            .iter()
            .filter(|p| packs.iter().any(|id| id == p.id))
            .map(|p| (p.id.into(), json!(p.version)))
            .collect(),
    )
}

pub fn compatible(id: &str, expected: &Value) -> bool {
    PACKS
        .iter()
        .any(|p| p.id == id && expected[id] == p.version)
}

pub fn current(packs: &[String], expected: &Value) -> bool {
    packs.iter().all(|id| compatible(id, expected))
}

pub fn valid_year(s: &str) -> bool {
    s.len() == 4 && s.starts_with("20") && s.bytes().all(|c| c.is_ascii_digit())
}

/// Older runners did not say whether dotnet includes an SDK.
pub(crate) fn revit_missing(probe: &Value, year: &str) -> Option<String> {
    let sdk = probe["dotnet_sdk"].as_bool()?;
    let years: Vec<_> = probe["revit_years"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| valid_year(s))
        .collect();
    let path = r"C:\Program Files\Autodesk";
    let revit = if years.is_empty() && year.is_empty() {
        Some(format!("No Revit installation in {path}."))
    } else if !year.is_empty() && !years.contains(&year) {
        let found = if years.is_empty() {
            "none".into()
        } else {
            years.join(", ")
        };
        Some(format!("Revit {year} is not in {path}. Found: {found}."))
    } else {
        None
    };
    match (sdk, revit) {
        (false, Some(revit)) => Some(format!("No .NET SDK on this machine. {revit}")),
        (false, None) => Some("No .NET SDK on this machine.".into()),
        (_, revit) => revit,
    }
}

pub fn validate_packs(packs: &[String], platform: &str) -> Api<()> {
    for id in packs {
        let p = PACKS
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| bad("Unknown add-on."))?;
        if !p.platforms.contains(&platform) {
            return Err(bad("That add-on needs a different operating system."));
        }
        if p.requires.is_some_and(|r| !packs.iter().any(|id| id == r)) {
            return Err(bad("Enable the required add-on first."));
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Machine {
    pub id: Uuid,
    pub revision: i64,
    pub kind: String,
    pub platform: String,
    address: String,
    runner: String,
    #[sqlx(skip)]
    target: Option<Target>,
}

#[derive(Debug)]
pub(crate) struct MachineBusy(pub(crate) &'static str);

impl std::fmt::Display for MachineBusy {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self.0)
    }
}

impl std::error::Error for MachineBusy {}

impl MachineBusy {
    pub(crate) fn check(reply: &Value) -> Result<()> {
        if reply["busy"] == true {
            return Err(Self("The paired runner is busy.").into());
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct Remote {
    pub app: App,
    pub machine: Machine,
    pub project: Uuid,
    pub run: Uuid,
    pub acceptance: bool,
    pub step: Option<Uuid>,
    pub revit_year: String,
}

// CLI paths can be pinned on the server. No path, program or command line
// comes from the browser, checkout or a model response.
pub(super) fn program(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| default.into())
}

/// Ends a connection whose machine went silent for a minute, as when it lost
/// its network: nothing else would tell the host.
pub(super) const ALIVE: [&str; 2] = ["-oServerAliveInterval=15", "-oServerAliveCountMax=4"];

/// Log why the SSH client itself failed. Anything but 255 is the runner's.
fn unreached(status: std::process::ExitStatus, err: &process::Capture) {
    if status.code() == Some(255) {
        let said = String::from_utf8_lossy(&err.bytes);
        Fault::read(status, true, &said).log(&said);
    }
}

/// The one refusal for an address outside the tailnet.
pub const NOT_TAILNET: &str = "Use the machine’s Tailscale name or tailnet IP.";
pub(crate) const TAILNET_OFFLINE: &str = "The Tailscale device is offline.";

/// The named production role. Any tag containing "prod" counts the same.
pub const PROD_TAG: &str = "tag:sf-prod";

pub(super) fn production(peer: &Value) -> bool {
    peer["Tags"].as_array().is_some_and(|tags| {
        tags.iter().any(|tag| {
            tag.as_str()
                .is_some_and(|s| s.to_lowercase().contains("prod"))
        })
    })
}

/// A device's Subfloor role: `tag:sf-test` means the server may work there,
/// as a dev machine or a test box. Any production tag makes it production.
/// Devices without either tag have no role.
fn role(peer: &Value) -> Option<&'static str> {
    let tags = peer["Tags"].as_array()?;
    let has = |name: &str| tags.iter().any(|tag| tag == name);
    if !has(super::boxes::TEST_TAG) && !has(PROD_TAG) {
        return None;
    }
    Some(if production(peer) { "prod" } else { "test" })
}

/// A name or address that can only mean a tailnet device: a Tailscale IP
/// (100.64.0.0/10 or fd7a:115c:a1e0::/48), a MagicDNS short name or a full
/// `.ts.net` name. Private, loopback and other addresses never qualify.
pub(crate) fn tailnet_address(s: &str) -> bool {
    match s.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            let [a, b, ..] = ip.octets();
            a == 100 && (64..128).contains(&b)
        }
        Ok(std::net::IpAddr::V6(ip)) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
        Err(_) => {
            let lower = s.to_ascii_lowercase();
            s.len() <= 200
                && lower != "localhost"
                && s.bytes().any(|c| c.is_ascii_alphabetic())
                && s.split('.').all(|label| {
                    label
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphanumeric)
                        && label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
                })
                && (!s.contains('.') || lower.ends_with(".ts.net"))
        }
    }
}

/// Devices deliberately advertised for Subfloor. No raw peer records,
/// machine keys or other users are returned to the browser. Production
/// devices are listed with role `prod` so they show as Production and are
/// never offered for dev or test use.
pub fn tagged_devices(overview: &Value) -> Vec<Value> {
    let mut devices: Vec<_> = overview["Peer"].as_object().into_iter()
        .flat_map(|peers| peers.values())
        .filter_map(|peer| {
            let role = role(peer)?;
            let name = peer["HostName"].as_str()?;
            let dns = peer["DNSName"].as_str().unwrap_or("").trim_end_matches('.');
            let platform = match peer["OS"].as_str()?.to_ascii_lowercase().as_str() {
                "darwin" | "macos" => "macos",
                "linux" => "linux",
                "windows" => "windows",
                _ => return None,
            };
            let address = if dns.is_empty() { name } else { dns };
            Some(json!({"name":name,"address":address,"platform":platform,"online":peer["Online"].as_bool(),"role":role}))
        }).collect();
    devices.sort_by(|a, b| a["address"].as_str().cmp(&b["address"].as_str()));
    devices
}

/// The tailnet devices a name or address means; the server itself is none.
fn peers<'a>(overview: &'a Value, name: &'a str) -> impl Iterator<Item = &'a Value> {
    let peers = overview["Peer"].as_object().into_iter();
    peers.flat_map(|p| p.values()).filter(move |p| {
        ["DNSName", "HostName"].iter().any(|field| {
            p[*field].as_str().is_some_and(|v| {
                v.trim_end_matches('.')
                    .eq_ignore_ascii_case(name.trim_end_matches('.'))
            })
        }) || p["TailscaleIPs"]
            .as_array()
            .is_some_and(|ips| ips.iter().any(|ip| ip.as_str() == Some(name)))
    })
}

fn tailnet(
    overview: &Value,
    name: &str,
    required_os: Option<&str>,
) -> (Option<bool>, &'static str) {
    if overview.get("Peer").and_then(Value::as_object).is_none() {
        return (None, "No Tailscale inventory. Check the server’s login.");
    }
    let mut matching = peers(overview, name);
    let Some(peer) = matching.next() else {
        return (None, "Device not found on the tailnet.");
    };
    if matching.next().is_some() {
        return (None, "Multiple devices match. Use the full Tailscale name.");
    }
    if production(peer) {
        return (Some(false), "Production devices cannot be used for dev.");
    }
    // tag:sf-test is the server's permission to work on any device.
    if !peer["Tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|tag| tag == super::boxes::TEST_TAG))
    {
        return (Some(false), super::boxes::MISSING_TAG);
    }
    if let Some(os) = required_os {
        let dns = peer["DNSName"].as_str().unwrap_or("").trim_end_matches('.');
        let address = dns.eq_ignore_ascii_case(name)
            || peer["TailscaleIPs"]
                .as_array()
                .is_some_and(|ips| ips.iter().any(|ip| ip == name));
        let dev = peer["Tags"].as_array().is_some_and(|tags| {
            tags.iter().all(Value::is_string)
                && tags.iter().any(|tag| tag == super::boxes::TEST_TAG)
        });
        let platform = peer["OS"].as_str().unwrap_or("").to_ascii_lowercase();
        if overview["BackendState"] != "Running"
            || !address
            || !dev
            || !(platform == os || (platform == "darwin" && os == "macos"))
        {
            return (
                Some(false),
                "Check the approved Tailscale address, operating system, tag:sf-test and server login.",
            );
        }
    }
    match peer["Online"].as_bool() {
        Some(true) => (Some(true), "Online on Tailscale."),
        Some(false) => (Some(false), TAILNET_OFFLINE),
        None => (None, "Tailscale did not report a device status."),
    }
}

fn busy_probe(unavailable: &impl Fn(&str) -> Value) -> Value {
    let mut probe = unavailable("The paired runner is busy.");
    probe["busy"] = json!(true);
    probe
}

impl Machine {
    /// The tailnet name the owner registered; empty for Local.
    pub fn address(&self) -> &str {
        &self.address
    }

    fn route(&self, status: &Value, trusted: bool) -> (Option<bool>, &'static str) {
        self.route_for(status, trusted, None)
    }

    fn route_for(&self, status: &Value, trusted: bool, host_peer: Option<&str>) -> (Option<bool>, &'static str) {
        let answer = tailnet(status, &self.address, trusted.then_some(&self.platform));
        if answer.0 != Some(true) {
            return answer;
        }
        if self.platform == "windows"
            && !peers(status, &self.address).any(|p| {
                p["OS"]
                    .as_str()
                    .is_some_and(|os| os.eq_ignore_ascii_case("windows"))
            })
        {
            return (Some(false), "The Windows dev target changed.");
        }
        // A shared dev target may be a DNS or IP alias of a different box
        // row. The same name on another node is not the reserved guest.
        let Ok(peer) = super::boxes::identity(status, &self.address) else {
            return (Some(false), super::boxes::WRONG_ID);
        };
        if let Some(expected) = host_peer {
            if peer != expected {
                return (Some(false), super::boxes::WRONG_ID);
            }
        } else if !boxes::exclusion::checking(self.id)
            || boxes::exclusion::peer(self.id).is_some_and(|reserved| reserved != peer)
        {
            return (Some(false), "The host has not reserved this test box.");
        }
        answer
    }

    fn runner_route(
        &self,
        status: &Value,
        state: &Path,
        trusted: bool,
    ) -> (Option<bool>, &'static str) {
        if !trusted && let Some(target) = self.tagged_route(state) {
            // Check this dev alias against the reservation. Transport also
            // checks the box's own address again when it opens the connection.
            let route = target.peer_id.as_deref().and_then(|peer| {
                let device = super::boxes::binding(status, &self.address, Some(peer)).ok()?;
                super::boxes::route(device)
            });
            return match route {
                Some(address) => tailnet(status, address, None),
                None => (Some(false), super::boxes::WRONG_ID),
            };
        }
        self.route(status, trusted)
    }

    async fn availability(&self, state: &Path, trusted: bool) -> (Option<bool>, &'static str) {
        if self.kind == "local" {
            return (Some(true), "The server is online.");
        }
        if self.address.is_empty() {
            return (None, "Add the machine’s connection details.");
        }
        if !tailnet_address(&self.address) {
            return (Some(false), NOT_TAILNET);
        }
        if let Ok(status) = super::boxes::status().await {
            return self.runner_route(&status, state, trusted);
        }
        (None, "Cannot read Tailscale status on the server.")
    }

    async fn manual_ssh(&self, state: &Path) -> Result<tokio::process::Command> {
        self.manual_ssh_for(state, None).await
    }

    async fn manual_ssh_for(&self, state: &Path, host_peer: Option<&str>) -> Result<tokio::process::Command> {
        if host_peer.is_none() && let Some(target) = self.tagged_route(state) {
            let mut cmd = super::boxes::connect(&target)
                .await
                .map_err(|_| anyhow::anyhow!("Check Tailscale access to the tagged runner."))?;
            cmd.arg(enroll::tagged_run());
            return Ok(cmd);
        }
        self.check_alias_for(state, host_peer).await?;
        let mut cmd = self.manual(state, false).await?;
        cmd.arg(MANUAL_RUNNER);
        Ok(cmd)
    }

    /// The SSH client for a command an agent asked for, still without it.
    /// Only a device the tailnet shows online with `tag:sf-test` and no
    /// production tag, and never this server: it is not its own peer.
    pub async fn connect(&self, state: &Path) -> Result<tokio::process::Command> {
        ensure!(self.kind != "local", "This is the server itself.");
        let target = self.target(state)?;
        let (available, why) = self.availability(state, target.is_some()).await;
        ensure!(available == Some(true), why);
        self.connection(state, target, None).await
    }

    async fn connection(
        &self, state: &Path, target: Option<Target>, host_peer: Option<&str>,
    ) -> Result<tokio::process::Command> {
        if let Some(target) = target {
            return target.connect(state, self);
        }
        if host_peer.is_none() && let Some(target) = self.tagged_route(state) {
            return super::boxes::connect(&target)
                .await
                .map_err(|_| anyhow::anyhow!("Check Tailscale access to the tagged machine."));
        }
        ensure!(!self.runner.is_empty(), "Its dev runner is not set up yet.");
        self.check_alias_for(state, host_peer).await?;
        self.manual(state, false).await
    }

    async fn check_alias_for(&self, state: &Path, host_peer: Option<&str>) -> Result<()> {
        // The alias must lead to the device just checked, not elsewhere.
        let mut ask = self.manual(state, true).await?;
        let settings = process::output(&mut ask, 256 * 1024).await?;
        let host = settings
            .lines()
            .find_map(|l| l.strip_prefix("hostname "))
            .unwrap_or_default();
        let status = super::boxes::status().await?;
        let (available, why) = self.route_for(&status, false, host_peer);
        ensure!(available == Some(true), why);
        ensure!(
            super::boxes::identity(&status, host) == super::boxes::identity(&status, &self.address),
            "Its SSH alias leads to another machine."
        );
        Ok(())
    }

    /// `settings` only prints what the connection would use (`ssh -G`).
    async fn manual(&self, state: &Path, settings: bool) -> Result<tokio::process::Command> {
        ensure!(self.target.is_none(), "Approved dev connection required");
        ensure!(!self.runner.is_empty(), "No dev runner assigned");
        let config = state.join("dev_ssh_config");
        let meta = tokio::fs::symlink_metadata(&config)
            .await
            .context("Missing dev SSH configuration")?;
        ensure!(
            meta.is_file() && meta.permissions().mode() & 0o077 == 0,
            "Dev SSH config must be private"
        );
        let mut cmd = process::command(&program("SF_DEV_SSH", "/usr/bin/ssh"), Path::new("/"));
        if settings {
            cmd.arg("-G");
        }
        cmd.arg("-F").arg(config).args([
            "-T",
            "-oBatchMode=yes",
            "-oClearAllForwardings=yes",
            "-oForwardAgent=no",
            "-oConnectTimeout=5",
            ALIVE[0],
            ALIVE[1],
            "-oStrictHostKeyChecking=yes",
            "--",
            &self.runner,
        ]);
        Ok(cmd)
    }

    async fn call(
        &self,
        state: &Path,
        target: Option<&Target>,
        header: Value,
        files: &[(std::path::PathBuf, u64)],
    ) -> Result<Value> {
        let room = header["proof_bytes"]
            .as_u64()
            .or(header["log_bytes"].as_u64());
        let limit = if let Some(room) = room {
            drive::reply_limit(usize::try_from(room)?)
        } else if header["operation"] == "test" {
            4096
        } else {
            256 * 1024
        };
        let mut data = serde_json::to_vec(&header)?;
        data.push(b'\n');
        let data = enroll::runner_input(target, data);
        let mut replaced = false;
        let (status, out, err) = loop {
            if replaced {
                self.preflight(state).await?;
            }
            let mut cmd = match target {
                Some(t) => t.ssh(state, self, false)?,
                None => self.manual_ssh(state).await?,
            };
            let run = process::stream_with_errors(&mut cmd, data.clone(), files, limit);
            let (status, out, err, _) = enroll::while_granted(target, state, run).await?;
            unreached(status, &err);
            if !status.success()
                && header["operation"] == "status"
                && target.is_none()
                && self.tagged_route(state).is_some()
                && (status.code() == Some(127)
                    || (status.code() == Some(1)
                        && !out.truncated
                        && serde_json::from_slice::<Value>(&out.bytes).is_ok_and(|v| {
                            matches!(v["blocked"].as_str(), Some("missing" | "tools"))
                        })))
            {
                anyhow::bail!(SHARED_SETUP);
            }
            if !status.success()
                && let Some(t) = target.filter(|t| t.install)
                && serde_json::from_slice::<Value>(&out.bytes)
                    .is_ok_and(|v| v["blocked"] == "binary")
            {
                // This server installed it and nobody changed it since:
                // replace it with the bundled runner, once, and call again.
                let upgraded = if replaced {
                    false
                } else {
                    match t.replace(state, self).await {
                        Err(error) if error.is::<MachineBusy>() => return Err(error),
                        other => other.unwrap_or(false),
                    }
                };
                if upgraded {
                    replaced = true;
                    eprintln!(
                        "Dev box {}: replaced the runner this server installed with version {}.",
                        self.id,
                        enroll::bundled_version()
                    );
                    continue;
                }
                anyhow::bail!(STALE_INSTALL);
            }
            break (status, out, err);
        };
        let value = self.read_reply(state, status, &out, &err)?;
        if let Some(t) = target {
            t.current(state)?;
        }
        let mut value = value;
        if replaced {
            value["replaced_runner"] = json!(true);
        }
        Ok(value)
    }

    /// Even a runner status probe can install an update on the guest.
    pub async fn checking(
        &self,
        db: &sqlx::PgPool,
    ) -> Result<Option<boxes::exclusion::Check>, &'static str> {
        self.checking_for(db, None).await
    }

    pub(crate) async fn checking_for(
        &self,
        db: &sqlx::PgPool,
        run: Option<Uuid>,
    ) -> Result<Option<boxes::exclusion::Check>, &'static str> {
        if self.kind == "local" {
            return Ok(None);
        }
        boxes::exclusion::reserve(db, self.id, run)
            .await
            .map(Some)
            .map_err(|denial| denial.message())
    }

    pub async fn inspect(&self, state: &Path) -> Value {
        self.inspect_runner(state, true).await
    }

    pub(crate) async fn free_runner(&self, state: &Path, inventory: bool) -> Result<Value> {
        let probe = self.inspect_runner(state, inventory).await;
        MachineBusy::check(&probe)?;
        Ok(probe)
    }

    async fn inspect_runner(&self, state: &Path, inventory: bool) -> Value {
        let target = match self.target(state) {
            Ok(target) => target,
            Err(e) => {
                return json!({"available":null,"runner":false,"tools":[],"detail":e.to_string()});
            }
        };
        let (available, why) = self.availability(state, target.is_some()).await;
        let unavailable =
            |detail: &str| json!({"available":available,"runner":false,"tools":[],"detail":detail});
        if available != Some(true) {
            return unavailable(why);
        }
        if self.kind == "local" {
            let script = "set -e\ncommand -v git >/dev/null\necho linux\nif test -x /usr/bin/python3; then echo live_drive; fi\nif command -v pm2 >/dev/null && command -v node >/dev/null; then echo pm2; fi\nif command -v initdb >/dev/null && command -v pg_ctl >/dev/null && command -v createdb >/dev/null && command -v psql >/dev/null; then echo postgres; fi";
            let probe = async {
                let tmp = process::scratch()?;
                std::fs::write(tmp.path().join(".git"), "")?;
                check_dev(tmp.path(), script, &[]).await
            };
            return match timeout(Duration::from_secs(5), probe).await {
                Ok(Ok((true, log))) => {
                    // The host's own unpacked browsers, never a system Chrome.
                    let browser = crate::components::browser::local();
                    let tools: Vec<_> = PACKS
                        .iter()
                        .filter(|p| {
                            log.lines().any(|line| line == p.id)
                                || (p.id == "browser" && browser.is_some())
                        })
                        .map(|p| p.id)
                        .collect();
                    let components = json!({"playwright-browsers":
                        {"version": browser.map(|b| b.version.to_string())}});
                    json!({"available":true,"runner":true,"tools":tools,"components":components,
                        "runner_version":env!("CARGO_PKG_VERSION"),"setup_test":true,
                        "pack_versions": PACKS.iter().filter(|p| p.platforms.contains(&"linux"))
                            .map(|p| (p.id.to_owned(),json!(p.version))).collect::<serde_json::Map<_,_>>(),
                        "revit_years":[], "test_packs":["linux","postgres","pm2","browser"], "live_drive":log.lines().any(|line| line == "live_drive"),"detail":"Local sandbox and Git are available."})
                }
                _ => unavailable(
                    "The local check sandbox could not start. Check Git, Bubblewrap and user namespaces.",
                ),
            };
        }
        if self.runner.is_empty() && self.tagged_route(state).is_none() {
            return unavailable("Pair a dev runner to run checks here.");
        }
        let request = json!({"protocol":1,"machine":self.id,"operation":"status","inventory":inventory});
        match timeout(
            Duration::from_secs(60),
            self.call(state, target.as_ref(), request, &[]),
        )
        .await
        {
            Ok(Ok(v)) if v["busy"] == true => busy_probe(&unavailable),
            Ok(Ok(v)) if v["ready"] == true => {
                let tools: Vec<_> = PACKS
                    .iter()
                    .filter(|p| {
                        v["tools"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|v| v == p.id))
                    })
                    .map(|p| p.id)
                    .collect();
                let version = v["runner_version"]
                    .as_str()
                    .filter(|s| s.len() <= 40 && super::pack::version(s));
                let versions: serde_json::Map<_, _> = PACKS
                    .iter()
                    .filter(|p| {
                        p.platforms.contains(&self.platform.as_str())
                            && v["pack_versions"][p.id].is_u64()
                    })
                    .map(|p| (p.id.into(), v["pack_versions"][p.id].clone()))
                    .collect();
                let tests: Vec<_> = PACKS
                    .iter()
                    .filter(|p| {
                        p.platforms.contains(&self.platform.as_str())
                            && v["test_packs"]
                                .as_array()
                                .is_some_and(|ids| ids.iter().any(|id| id == p.id))
                    })
                    .map(|p| p.id)
                    .collect();
                let mut years: Vec<_> = v["revit_years"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|s| valid_year(s) && self.platform == "windows")
                    .collect();
                years.sort_unstable();
                years.dedup();
                let components = crate::components::observed(&self.platform, &v["components"]);
                // The Playwright versions it keeps for projects. A runner
                // before 1.6.0 names none and keeps a single version.
                let kept = v["project_browsers"].as_array().map(|all| {
                    all.iter()
                        .filter_map(|v| crate::components::catalog::Version::parse(v.as_str()?))
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                });
                let mut probe = json!({"available":true,"runner":true,"tools":tools,"live_drive":v["live_drive"] == 1,"components":components,"project_browsers":kept,
                    "detail":if v["replaced_runner"] == true {
                        REPLACED.as_str()
                    } else if fifteen_minute_runner(&json!(version)) {
                        "Paired dev runner is online, but its version stops each check at 15 minutes. Replace it with this server's copy."
                    } else {
                        "Paired dev runner is online."
                    },"named_checks":v["named_checks"]==1,"runner_version":version,"pack_versions":versions,
                    "test_packs":tests,"setup_test":v["setup_test"] == true && version.is_some(), "revit_years":years,
                    "test_files":v["test_files"] == 1,
                    "legacy":v.get("pack_versions").is_none() && v.get("runner_version").is_none()});
                let hardware = &v["hardware"];
                let graphics: Vec<_> = hardware["graphics"].as_array().into_iter().flatten()
                    .filter_map(|card| {
                        let name = card["name"].as_str().filter(|s| s.len() <= 160 && !s.chars().any(char::is_control))?;
                        Some(json!({"name":crate::vault::detect::box_output(name),"dedicated":card["dedicated"].as_bool()}))
                    }).take(16).collect();
                probe["hardware"] = json!({
                    "os":hardware["os"].as_str().filter(|s| s.len() <= 160 && !s.chars().any(char::is_control))
                        .map(crate::vault::detect::box_output),
                    "memory_bytes":hardware["memory_bytes"].as_u64(),
                    "graphics":graphics
                });
                probe["executables"] = json!(v["executables"].as_array().into_iter().flatten()
                    .filter_map(Value::as_str).filter(|s| s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b)))
                    .take(64).collect::<Vec<_>>());
                if self.platform == "windows"
                    && let Some(sdk) = v["dotnet_sdk"].as_bool()
                {
                    probe["dotnet_sdk"] = json!(sdk);
                }
                // The bundled Linux runner remains online without Bubblewrap
                // but drops all isolated tests. Only the reserved Tailscale
                // route can repair this prerequisite during Test setup.
                if self.platform == "linux"
                    && version == Some(enroll::bundled_version())
                    && v["setup_test"] == false
                    && v["live_drive"] == 0
                    && v["test_packs"].as_array().is_some_and(Vec::is_empty)
                    && self.tagged_route(state).is_some()
                {
                    probe["can_prepare"] = json!(true);
                    probe["detail"] = json!(
                        "Test setup can restore Bubblewrap for isolated checks on this shared machine."
                    );
                }
                probe
            }
            Ok(Ok(_)) => {
                unavailable("Runner found. Check Git, the shell and free space on the dev target.")
            }
            Ok(Err(e)) if e.is::<MachineBusy>() => busy_probe(&unavailable),
            Ok(Err(e)) if e.to_string() == STALE_INSTALL => unavailable(STALE_INSTALL),
            Ok(Err(e)) if ["Dev runner exited ", "The dev runner", "Wrong dev runner identity"]
                .iter().any(|prefix| e.to_string().starts_with(prefix)) => {
                unavailable(&e.to_string())
            }
            Ok(Err(e)) if e.to_string() == SHARED_SETUP => {
                let mut missing = unavailable(SHARED_SETUP);
                missing["can_prepare"] = json!(true);
                missing
            }
            _ if self.tagged_route(state).is_some() => unavailable(
                "The shared runner could not be verified. Check Tailscale access and the box account.",
            ),
            _ => unavailable(
                "Check the connection to the machine, its SSH host key, runner pairing and operating system.",
            ),
        }
    }
}

impl Machine {
    /// Send a verified component and run its installer. The header names
    /// the version, SHA-256, size and signer (and for browsers each
    /// archive); the bytes stream from the server's cache in that order. A
    /// busy runner may close its input early.
    pub async fn install_component(
        &self,
        state: &Path,
        header: Value,
        files: &[(PathBuf, u64)],
    ) -> Result<Value> {
        let target = self.preflight(state).await?;
        let mut line = serde_json::to_vec(&header)?;
        line.push(b'\n');
        let line = enroll::runner_input(target.as_ref(), line);
        let mut cmd = match &target {
            Some(t) => t.ssh(state, self, false)?,
            None => self.manual_ssh(state).await?,
        };
        let send = process::stream_with_errors(&mut cmd, line, files, 64 * 1024);
        let (status, out, err, sent) = enroll::while_granted(target.as_ref(), state, send).await?;
        let value = self.read_reply(state, status, &out, &err)?;
        ensure!(
            sent || value["busy"] == true,
            "The runner closed its input early"
        );
        if value["busy"] != true {
            ensure!(
                value["component"]["id"] == header["id"]
                    && value["component"]["version"] == header["version"],
                "Mismatched component response"
            );
        }
        if let Some(t) = &target {
            t.current(state)?;
        }
        Ok(value)
    }

    fn read_reply(
        &self, state: &Path, status: std::process::ExitStatus,
        out: &process::Capture, err: &process::Capture,
    ) -> Result<Value> {
        if self.platform == "windows" {
            super::remote::log_box_setup(err);
        }
        let detail = || {
            let private = [state.to_str().unwrap_or_default(), &self.address, &self.runner];
            format!("{}{}", super::boxes::output_tail(&out.diagnostic(), &private),
                super::boxes::output_tail(&err.diagnostic(), &private))
        };
        ensure!(status.success(), "Dev runner exited with {status}.{}", detail());
        ensure!(!out.truncated, "The dev runner's answer exceeded the output limit.{}", detail());
        let value: Value = serde_json::from_slice(&out.bytes).map_err(|error| {
            if out.bytes.is_empty() && err.bytes.is_empty() {
                anyhow::anyhow!("The dev runner did not answer.")
            } else {
                anyhow::anyhow!("The dev runner returned an unreadable answer ({error}).{}", detail())
            }
        })?;
        ensure!(
            value["protocol"] == 1
                && value["machine"] == self.id.to_string()
                && value["platform"] == self.platform,
            "Wrong dev runner identity.{}", detail()
        );
        Ok(value)
    }

    /// The runner's `files` operation: the list of a project's test files,
    /// then the objects it asked for, in that order.
    pub(crate) async fn sync_files(
        &self,
        state: &Path,
        project: Uuid,
        list: Vec<u8>,
        objects: &[(PathBuf, u64)],
    ) -> Result<Value> {
        self.sync_files_for(state, project, list, objects, None).await
    }

    pub(crate) async fn sync_files_for(
        &self, state: &Path, project: Uuid, list: Vec<u8>, objects: &[(PathBuf, u64)],
        host_peer: Option<&str>,
    ) -> Result<Value> {
        let target = if let Some(peer) = host_peer {
            let target = self.target(state)?;
            let status = super::boxes::status().await?;
            let (available, why) = self.route_for(&status, target.is_some(), Some(peer));
            ensure!(available == Some(true), why);
            target
        } else {
            self.preflight(state).await?
        };
        let header = json!({"protocol":1,"operation":"files","machine":self.id,"project":project,
            "bytes":list.len()});
        let mut data = serde_json::to_vec(&header)?;
        data.push(b'\n');
        data.extend_from_slice(&list);
        let data = enroll::runner_input(target.as_ref(), data);
        let mut cmd = match &target {
            Some(t) => t.ssh(state, self, false)?,
            None => self.manual_ssh_for(state, host_peer).await?,
        };
        // A reply can name thousands of missing files.
        let send = process::stream(&mut cmd, data, objects, 4 * 1024 * 1024);
        let (status, out, sent) = enroll::while_granted(target.as_ref(), state, send).await?;
        ensure!(
            status.success() && !out.truncated,
            "Runner did not return a bounded response"
        );
        let mut value: Value = serde_json::from_slice(&out.bytes)?;
        ensure!(
            value["protocol"] == 1
                && value["machine"] == self.id.to_string()
                && value["platform"] == self.platform
                && value["files"]["ready"].is_boolean(),
            "Wrong dev runner identity"
        );
        ensure!(sent, "The runner closed its input early");
        if let Some(t) = &target {
            t.current(state)?;
        }
        Ok(value["files"].take())
    }

    /// The caller has already checked the target, binding and status. A
    /// status-only response or a receipt for a different test proves nothing.
    pub async fn test_setup(
        &self,
        state: &Path,
        pack: &Pack,
        year: &str,
        version: &Value,
    ) -> Result<(Option<String>, String)> {
        let mut output = String::new();
        let observed = if self.kind == "local" {
            super::pack::test(pack.id).await?
        } else {
            let run = Uuid::new_v4();
            let header = json!({"operation":"test","protocol":1,"machine":self.id,"run":run,
                "pack":pack.id,"version":pack.version,"revit_year":year});
            let target = self.preflight(state).await?;
            let receipt = self.call(state, target.as_ref(), header, &[]).await?;
            MachineBusy::check(&receipt)?;
            ensure!(
                receipt["ready"] == true
                    && receipt["run"] == run.to_string()
                    && receipt["pack"] == pack.id
                    && receipt["version"] == pack.version
                    && receipt["revit_year"] == year
                    && receipt["runner_version"] == *version,
                "Mismatched setup response"
            );
            match receipt["passed"]
                .as_bool()
                .context("Missing test outcome")?
            {
                true => Some(
                    receipt["observed"]
                        .as_str()
                        .context("Missing version")?
                        .to_owned(),
                ),
                false => {
                    if let Some(log) = receipt["log"].as_str() {
                        output = crate::full::Kept::of(None, "setup", "add-on check", &box_log(log))?
                            .end(checks::SETUP_LOG);
                    }
                    None
                }
            }
        };
        if let Some(s) = &observed {
            ensure!(
                super::pack::valid_observation(pack.id, s, year),
                "Missing or invalid setup version"
            );
        }
        Ok((observed, output))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Verification<'a> {
    Direct,
    Reviewed,
    Named,
    Baseline(&'a super::baseline::Lease<'a>),
}

impl Remote {
    pub(crate) async fn alternate(
        app: &App,
        run: Uuid,
        tries: i32,
        waiting: bool,
        step: Uuid,
    ) -> Result<Option<Self>> {
        if tries == 0 && !waiting {
            return Ok(None);
        }
        #[derive(sqlx::FromRow)]
        struct Target {
            project_id: Uuid,
            revit_year: String,
            #[sqlx(flatten)]
            machine: Machine,
        }
        let targets = sqlx::query_as::<_, Target>(
            "SELECT c.project_id,r.revit_year,d.*
             FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN projects p ON p.id=c.project_id AND p.machine_id=r.machine_id
             JOIN dev_machines primary_target ON primary_target.id=r.machine_id
             JOIN project_environments e ON e.project_id=p.id
             JOIN dev_machines d ON d.id=e.machine_id AND d.platform=primary_target.platform
             LEFT JOIN box_aliases a ON a.machine_id=d.id
             LEFT JOIN box_aliases b ON b.machine_id=primary_target.id
             WHERE r.id=$1 AND NOT r.cancel_requested AND p.environment_revision=r.environment_revision
                AND coalesce(a.box_id,d.id)<>coalesce(b.box_id,primary_target.id)
                AND e.verify=r.verify AND e.packs=r.packs
                AND e.named_checks=r.named_checks AND e.revit_year=r.revit_year
                AND NOT EXISTS(SELECT FROM machine_maintenance m WHERE m.machine_id=d.id AND m.paused)
             ORDER BY d.id OFFSET $2 LIMIT $3",
        )
        .bind(run)
        .bind(if waiting { 0 } else { tries - 1 })
        .bind((!waiting).then_some(1_i64))
        .fetch_all(&app.db)
        .await?;
        for target in targets {
            let alternative = Self {
                app: app.clone(),
                machine: target.machine,
                project: target.project_id,
                run,
                acceptance: false,
                step: Some(step),
                revit_year: target.revit_year,
            };
            if waiting && alternative.machine.kind != "local" {
                // A free reservation alone does not make a fitting target
                // usable. Fall back to the saved target if all runners are busy.
                if alternative.authorized(Verification::Reviewed).await.is_err() {
                    continue;
                }
                let probe = alternative.machine.checkout(
                    app, Work::Request, Some(run), Some(alternative.project),
                    tagged::CheckoutFor::Probe { prepare: false, inventory: false },
                ).await;
                if !probe.is_ok_and(|ready| ready.probe["runner"] == true) {
                    continue;
                }
            }
            return Ok(Some(alternative));
        }
        Ok(None)
    }

    pub(super) async fn verify(
        &self,
        checkout: &Checkout,
        tree: &str,
        script: &str,
        packs: &[String],
        mode: Verification<'_>,
        keep: &super::Keep<'_>,
    ) -> Result<checks::Execution> {
        let named = matches!(mode, Verification::Named | Verification::Baseline(_));
        let v = self
            .execute(checkout, tree, script, packs, None, mode)
            .await?;
        let m = &self.machine;
        if let Some(bench) = keep.bench {
            // A runner from before this sends none.
            let sent = serde_json::from_value::<Vec<_>>(v["benchmarks"].clone());
            bench.sent(&sent.unwrap_or_default());
        }
        let log = v["log"].as_str().context("Missing dev runner log")?;
        let passed = v["passed"].as_bool().context("Missing dev runner result")?;
        if self.acceptance || named {
            ensure!(
                v["unchanged"].is_boolean() && v["code"].is_i64(),
                "Incomplete remote verification receipt"
            );
        }
        let code = v["code"].as_i64();
        let log = crate::full::Kept::of(keep.files, &keep.name, "remote saved check", &box_log(log))?;
        if !matches!(mode, Verification::Direct) {
            if v["unchanged"] == false {
                return Err(checks::Stop::ChangedFiles
                    .with_output(remote_changes(&v), &log.end(checks::SETUP_LOG)));
            }
            ensure!(
                code.is_none_or(|code| (code == 0) == passed),
                "Inconsistent remote verification result"
            );
            if let Some(code @ (126 | 127)) = code {
                return Err(checks::Stop::Unavailable(code).with_output(
                    "Cannot start the remote saved check.",
                    &log.end(checks::SETUP_LOG),
                ));
            }
        }
        Ok(checks::Execution {
            passed,
            code,
            head: format!("Remote saved check · {} · {}\n", m.kind, m.platform),
            log,
            note: if passed { checks::new_paths(receipt_paths(&v, "untracked_paths")) } else { String::new() },
        })
    }

    pub(super) async fn drive(
        &self,
        checkout: &Checkout,
        tree: &str,
        script: &str,
        packs: &[String],
        round: usize,
        lease: Option<&super::baseline::Lease<'_>>,
    ) -> Result<drive::Observation> {
        let mode = lease.map_or(Verification::Reviewed, Verification::Baseline);
        let mut v = self
            .execute(checkout, tree, script, packs, Some(round), mode)
            .await?;
        ensure!(
            v["live_drive"] == 1 && v["round"] == round && v["project"] == self.project.to_string(),
            "Missing or mismatched Live drive response"
        );
        ensure!(v["unchanged"].is_boolean(), "Missing Live drive result");
        if v["unchanged"] == false {
            let raw = v["observation"]["log"].as_str().unwrap_or_default();
            let log = crate::full::Kept::of(None, "setup", "live drive", &box_log(raw))?;
            return Err(checks::Stop::ChangedFiles
                .with_output(remote_changes(&v), &log.end(checks::SETUP_LOG)));
        }
        let mut observed: drive::Observation =
            serde_json::from_value(v["observation"].take()).context("Missing Live drive observation")?;
        observed.note_new_paths(receipt_paths(&v, "untracked_paths"));
        Ok(observed)
    }

    async fn authorized(&self, mode: Verification<'_>) -> Result<()> {
        let m = &self.machine;
        // Reconfirm the grant just before any project bytes leave the server.
        let valid = if let Verification::Baseline(lease) = mode {
            lease.authorized().await?;
            true
        } else if self.acceptance {
            crate::acceptance::authorized(&self.app.db, self.run)
                .await
                .is_ok()
        } else {
            sqlx::query_scalar::<_,bool>(
            "SELECT EXISTS(SELECT FROM runs r JOIN conversations c ON r.conversation_id=c.id
             JOIN members a ON a.project_id=c.project_id AND a.login=c.owner_login
             JOIN projects p ON p.id=c.project_id JOIN dev_machines d ON d.id=$3
             JOIN project_environments e ON e.project_id=p.id AND e.machine_id=d.id
             WHERE r.id=$1 AND p.id=$2 AND p.machine_id=r.machine_id AND p.environment_revision=r.environment_revision
               AND (d.id=p.machine_id OR ($5 AND e.verify=r.verify AND e.packs=r.packs
                    AND e.named_checks=r.named_checks AND e.revit_year=r.revit_year))
               AND d.revision=$4 AND NOT r.cancel_requested AND r.status='running')"
        ).bind(self.run).bind(self.project).bind(m.id).bind(m.revision)
            .bind(matches!(mode, Verification::Reviewed | Verification::Named))
            .fetch_one(&self.app.db).await?
        };
        ensure!(valid, "Dev settings or project access changed.");
        Ok(())
    }

    async fn execute(
        &self,
        checkout: &Checkout,
        tree: &str,
        script: &str,
        packs: &[String],
        round: Option<usize>,
        mode: Verification<'_>,
    ) -> Result<Value> {
        let work = if self.acceptance {
            Work::Acceptance(self.run)
        } else if let Verification::Baseline(lease) = mode {
            lease.work()
        } else if let Some(step) = self.step {
            Work::Step(step)
        } else {
            Work::Run(self.run)
        };
        self.execute_once(checkout, tree, script, packs, round, mode, work).await
    }

    async fn execute_once(
        &self,
        checkout: &Checkout,
        tree: &str,
        script: &str,
        packs: &[String],
        round: Option<usize>,
        mode: Verification<'_>,
        work: Work,
    ) -> Result<Value> {
        let run =
            (!self.acceptance && !matches!(mode, Verification::Baseline(_))).then_some(self.run);
        let mut guard = None;
        let mut retrying = false;
        loop {
            let checkout_box = || async {
                self.authorized(mode).await?;
                self.machine.checkout(&self.app, work, run, Some(self.project),
                    tagged::CheckoutFor::Check).await
            };
            let ready = if matches!(mode, Verification::Baseline(_)) {
                exclusion::brief(checkout_box).await?
            } else {
                exclusion::acquire(&self.app, work, checkout_box).await?
            };
            self.authorized(mode).await?;
            if self.machine.platform == "windows" && ready.shared() {
                let reservation = windows::Reservation::begin(self, ready).await;
                let result = exclusion::acquire(&self.app, work, || {
                    self.checked(checkout, tree, script, packs, (round, mode), None, reservation.probe())
                }).await;
                reservation.finish().await?;
                return result;
            }
            if !retrying && round.is_none() && ready.shared() {
                guard = retry::Guard::capture(self, checkout, mode).await;
            }
            let result = exclusion::acquire(&self.app, work, || {
                self.checked(checkout, tree, script, packs, (round, mode),
                    guard.as_ref().filter(|_| retrying), &ready.probe)
            }).await;
            let Some(claim) = &ready.guest else { return result };
            // A managed guest powers down on release. Observe the actual
            // executable before that reset, then change only a clean machine.
            let gap = match (
                guard.as_ref().filter(|_| !retrying),
                result
                    .as_ref()
                    .ok()
                    .and_then(|receipt| retry::missing(receipt, &self.machine.platform)),
                boxes::exclusion::reserved(self.machine.id),
            ) {
                (Some(guard), Some(tool), Some((machine, target)))
                    if boxes::repair::missing(&target, tool).await == Ok(true) =>
                {
                    Some((guard, tool, machine))
                }
                _ => None,
            };
            let released = boxes::lease::release(&self.app, claim).await?;
            let Some((guard, tool, machine)) = gap else {
                return result;
            };
            if !matches!(
                released,
                boxes::lease::Released::Clean | boxes::lease::Released::Reset
            ) {
                return result;
            }
            guard.check(self, checkout, tree, mode).await?;
            if !boxes::repair::prerequisites(&self.app, claim, &[tool.to_owned()]).await? {
                return result;
            }
            guard.check(self, checkout, tree, mode).await?;
            boxes::lease::event(
                &self.app,
                machine,
                "check_retry",
                None,
                Some(self.run),
                json!({"code":127,"tool":tool,"tree":tree}),
            )
            .await;
            retrying = true;
        }
    }

    async fn checked(
        &self,
        checkout: &Checkout,
        tree: &str,
        script: &str,
        packs: &[String],
        invocation: (Option<usize>, Verification<'_>),
        retry: Option<&retry::Guard>,
        probe: &Value,
    ) -> Result<Value> {
        let (round, mode) = invocation;
        self.authorized(mode).await?;
        let original = (checkout, tree);
        let m = &self.machine;
        let state = &self.app.cfg.state;
        let named =
            round.is_none() && matches!(mode, Verification::Named | Verification::Baseline(_));
        if let Verification::Baseline(lease) = mode {
            ensure!(
                lease.matches(self, tree, packs, probe),
                "Dev setup changed."
            );
        }
        ensure!(
            probe["runner"] == true,
            "{}",
            probe["detail"]
                .as_str()
                .unwrap_or("Remote runner unavailable")
        );
        let has = |id: &str| {
            probe["tools"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == id))
        };
        if packs.iter().any(|id| id == "revit")
            && let Some(reason) = revit_missing(&probe, &self.revit_year)
        {
            anyhow::bail!("{reason}");
        }
        // The host prepares the browsers, below; an operator installs nothing.
        ensure!(
            packs.iter().all(|p| p == "browser" || has(p)),
            "Install the required add-ons on the dev target."
        );
        ensure!(
            if probe["legacy"] == true {
                packs
                    .iter()
                    .all(|id| PACKS.iter().any(|p| p.id == id && p.version == 1))
            } else {
                current(packs, &probe["pack_versions"])
            },
            "The runner does not support the saved add-on versions. Check Add-ons."
        );
        ensure!(
            self.revit_year.is_empty()
                || (probe["setup_test"] == true
                    && probe["revit_years"]
                        .as_array()
                        .is_some_and(|years| years.iter().any(|y| y == &self.revit_year))),
            "Check the selected Revit year and update the paired runner."
        );
        ensure!(
            round.is_none() || probe["live_drive"] == true,
            "Update the paired dev runner to enable Live drive."
        );
        ensure!(
            !named || (probe["named_checks"] == true && current(packs, &probe["pack_versions"])),
            "Update the paired runner to enable named checks."
        );
        if retry.is_some() && packs.iter().any(|id| id == "linux") {
            let linux = PACKS
                .iter()
                .find(|pack| pack.id == "linux")
                .expect("Linux pack");
            ensure!(
                m.test_setup(state, linux, "", &probe["runner_version"])
                    .await?
                    .0
                    .is_some(),
                "The repaired runner could not verify the Linux add-on."
            );
        }
        let flat = super::git::flat(checkout, tree).await?;
        let (checkout, tree) = flat
            .as_ref()
            .map_or((checkout, tree), |f| (&f.checkout, f.tree.as_str()));
        let mut browser = None;
        if packs.iter().any(|p| p == "browser") {
            use crate::components::{browser as component, project_browsers};
            let prepared = probe["components"]["playwright-browsers"]["version"]
                .as_str()
                .and_then(crate::components::catalog::Version::parse);
            let files = super::lockfiles(&checkout.path, tree).await?;
            match project_browsers::wanted(prepared, &files) {
                Some(version) => {
                    browser = project_browsers::remote(state, m, probe, version).await?;
                }
                None => ensure!(has("browser"), "{}", component::NOT_PREPARED),
            }
        }
        // The machine gets the test files before the check starts, or the
        // check does not start and says which machine could not.
        let name: String = sqlx::query_scalar("SELECT name FROM dev_machines WHERE id=$1")
            .bind(m.id)
            .fetch_one(&self.app.db)
            .await?;
        let project = crate::test_files::Project::of(&self.app, self.project);
        self.authorized(mode).await?;
        let tests = crate::test_files::to_runner(
            state,
            m,
            &name,
            &project,
            &checkout.path,
            tree,
            probe["test_files"] == true,
            None,
        )
        .await?;
        let scratch = super::scratch::create()?;
        let (pack, bytes) = checkout.export(tree, scratch.path()).await?;
        let target = m.preflight(state).await?;
        if matches!(mode, Verification::Baseline(_)) {
            ensure!(target.is_some() || m.reserved_tagged());
        }
        self.authorized(mode).await?;
        // A runner before 1.5.0 has a clock: this is the most it takes. One
        // before 1.3.0 ignores it and keeps its own 15 minutes.
        let mut header = json!({"protocol":1,"operation":"verify","machine":m.id,"project":self.project,
            "run":self.run,"tree":tree,"script":script,"packs":packs,"bytes":bytes,
            "limit_seconds":31 * 86400});
        // The run and tree are identical across checks, so bind each reply
        // to the individual invocation without transmitting the label.
        let invocation = named.then(Uuid::new_v4);
        if let Some(id) = invocation {
            header["check_id"] = json!(id);
        }
        if !self.revit_year.is_empty() {
            header["revit_year"] = json!(self.revit_year);
        }
        if let Some(version) = browser {
            header["browser"] = json!(version.to_string());
        }
        if tests.is_some() {
            header["test_files"] = json!(true);
        }
        if let Some(round) = round {
            header["operation"] = json!("drive");
            header["round"] = json!(round);
            header["proof_bytes"] = json!(crate::scheduler::memory::room());
            if m.platform == "linux" {
                header["setup"] = json!(super::check_setup(packs));
            }
        } else {
            // A runner before 1.5.0 returns the first 32 KiB of the output.
            header["log_bytes"] = json!(crate::scheduler::memory::room() / 4);
        }
        if let Some(guard) = retry {
            guard.check(self, original.0, original.1, mode).await?;
        }
        let started = std::time::Instant::now();
        let v = match m.call(state, target.as_ref(), header, &[(pack.path().to_owned(), bytes)]).await {
            Ok(v) => v,
            // An older runner ends a long step itself, after its own 15 minutes.
            Err(_)
                if fifteen_minute_runner(&probe["runner_version"])
                    && started.elapsed() >= Duration::from_secs(890) =>
            {
                anyhow::bail!(old_runner_limit(&probe["runner_version"]))
            }
            Err(e) => return Err(e.context("No verified response from the dev runner")),
        };
        MachineBusy::check(&v)?;
        if matches!(mode, Verification::Baseline(_)) {
            ensure!(
                v["runner_version"] == probe["runner_version"]
                    && v["busy"] == false
                    && current(packs, &v["pack_versions"]),
                "Mismatched setup runner or add-on versions"
            );
        }
        ensure!(
            v["run"] == self.run.to_string()
                && v["tree"] == tree
                && v["ready"] == true
                && invocation.is_none_or(|id| v["check_id"] == id.to_string()
                    && v["project"] == self.project.to_string()
                    && v["busy"] == false
                    && current(packs, &v["pack_versions"]))
                && (self.revit_year.is_empty() || v["revit_year"] == self.revit_year),
            "Mismatched remote verification response"
        );
        Ok(v)
    }
}

fn box_log(log: &str) -> String {
    use crate::vault::detect::{self, At, Direction};
    detect::seen(At::new("remote saved check", Direction::Command), log);
    detect::box_output(log)
}

fn receipt_paths<'a>(receipt: &'a Value, key: &str) -> impl Iterator<Item = String> + 'a {
    receipt[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned)
}

fn remote_changes(receipt: &Value) -> String {
    checks::changed_paths(receipt_paths(receipt, "changed_paths"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runners_before_the_step_limit_are_named_with_the_fix() {
        for old in [
            json!("1.2.0"),
            json!("1.2.9"),
            json!("0.9.1"),
            Value::Null,
            json!("x"),
        ] {
            assert!(fifteen_minute_runner(&old), "{old}");
        }
        for new in ["1.3.0", "1.3.1", "1.10.0", "2.0.0"] {
            assert!(!fifteen_minute_runner(&json!(new)), "{new}");
        }
        let line = old_runner_limit(&json!("1.2.0"));
        assert!(
            line.contains("(1.2.0) stops each check at 15 minutes")
                && line.contains("this server's copy")
        );
        assert!(!line.contains('\n') && !STALE_INSTALL.contains('\n'));
        // The bundled runner is the first that takes the server's limit.
        let bundled = include_str!("../../scripts/subfloor-dev-runner");
        let version = bundled
            .split("RUNNER_VERSION = \"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        assert!(!fifteen_minute_runner(&json!(version)));
    }
    #[test]
    fn a_tagged_runner_requires_live_identity_and_the_same_reservation() {
        let machine = Machine {
            id: Uuid::new_v4(),
            revision: 1,
            kind: "tailscale".into(),
            address: "builder.example.ts.net".into(),
            platform: "linux".into(),
            runner: "builder".into(),
            target: None,
        };
        let mut status = json!({"BackendState":"Running", "Self":{"ID":"host"},
            "Peer":{"guest":{"Online":true,"Tags":["tag:sf-test"],
            "OS":"linux","DNSName":"builder.example.ts.net."}}});
        for approved in [false, true] {
            status["Peer"]["guest"]["ID"] = Value::Null;
            assert_eq!(machine.route(&status, approved).0, Some(false));
            status["Peer"]["guest"]["ID"] = json!("guest");
            assert_eq!(machine.route(&status, approved).0, Some(false));
            let _reservation = boxes::exclusion::fixture(machine.id, "guest");
            assert_eq!(machine.route(&status, approved).0, Some(true));
            status["Peer"]["guest"]["ID"] = json!("another");
            assert_eq!(machine.route(&status, approved).0, Some(false));
            status["Peer"]["guest"]
                .as_object_mut()
                .unwrap()
                .remove("ID");
            assert_eq!(machine.route(&status, approved).0, Some(false));
        }
    }

    #[test]
    fn only_a_shared_runner_follows_the_renamed_reserved_guest() {
        let state = tempfile::tempdir().unwrap();
        let state = state.path();
        let mut machine = Machine {
            id: Uuid::new_v4(),
            revision: 1,
            kind: "tailscale".into(),
            address: "old.example.ts.net".into(),
            platform: "linux".into(),
            runner: String::new(),
            target: None,
        };
        let mut status = json!({"BackendState":"Running", "Self":{"ID":"host"},
            "Peer":{"guest":{"ID":"stable","Online":true,"Tags":["tag:sf-test"],
            "OS":"linux","DNSName":"new.example.ts.net."}}});
        assert_ne!(machine.runner_route(&status, state, false).0, Some(true));
        let _reservation = boxes::exclusion::fixture(machine.id, "stable");
        assert!(machine.matches_peer(state, &status, "stable"));
        assert_eq!(machine.runner_route(&status, state, false).0, Some(true));
        assert_ne!(machine.runner_route(&status, state, true).0, Some(true));
        status["Peer"]["guest"]["Online"] = json!(false);
        assert_eq!(machine.runner_route(&status, state, false).0, Some(false));
        status["Peer"]["guest"]["Online"] = json!(true);
        status["Peer"]["guest"]["Tags"] = json!(["tag:sf-test", "tag:prod"]);
        assert!(!machine.matches_peer(state, &status, "stable"));
        assert_eq!(machine.runner_route(&status, state, false).0, Some(false));
        status["Peer"]["guest"]["Tags"] = json!(["tag:sf-test"]);
        status["Peer"]["other"] = json!({"ID":"other","Online":true,"Tags":["tag:sf-test"],
            "OS":"linux","DNSName":"old.example.ts.net."});
        assert!(!machine.matches_peer(state, &status, "stable"));
        assert_eq!(machine.runner_route(&status, state, false).0, Some(false));
        status["Peer"].as_object_mut().unwrap().remove("other");
        machine.runner = "manual-alias".into();
        std::fs::write(state.join("dev_ssh_config"), "").unwrap();
        assert!(!machine.matches_peer(state, &status, "stable"));
        assert_ne!(machine.runner_route(&status, state, false).0, Some(true));
    }

    #[test]
    fn checks_only_the_named_dev_peer() {
        let state = json!({"Peer":{"one":{"HostName":"work","TailscaleIPs":["100.64.0.8"],"Online":true,"Tags":["tag:sf-test"]},
            "two":{"HostName":"release","Tags":["tag:sf-prod"],"Online":true},
            "three":{"HostName":"untagged","Online":true},
            "four":{"HostName":"retired","Online":true,"Tags":["tag:sf-dev"]}}});
        assert_eq!(tailnet(&state, "work", None).0, Some(true));
        // Every remote machine needs tag:sf-test, paired by hand or not.
        for name in ["untagged", "retired"] {
            assert_eq!(
                tailnet(&state, name, None),
                (Some(false), crate::runner::boxes::MISSING_TAG)
            );
        }
        assert_eq!(tailnet(&state, "100.64.0.8", None).0, Some(true));
        assert_eq!(tailnet(&state, "release", None).0, Some(false));
        assert_eq!(tailnet(&state, "other", None).0, None);
    }
    #[test]
    fn one_test_tag_and_production_listed_apart() {
        let peer = |tags: Value| json!({"HostName":"box","OS":"linux","Online":true,"Tags":tags});
        let listed = |tags: Value| {
            tagged_devices(&json!({"Peer":{"k":peer(tags)}}))
                .first()
                .map(|d| d["role"].as_str().unwrap().to_owned())
        };
        // A tag:sf-test device is offered for dev and test use alike.
        assert_eq!(listed(json!(["tag:sf-test"])).as_deref(), Some("test"));
        // The retired tag:sf-dev and tag:sf-hv no longer count.
        assert_eq!(listed(json!(["tag:sf-dev"])), None);
        assert_eq!(listed(json!(["tag:sf-hv"])), None);
        assert_eq!(listed(json!([])), None);
        // Production shows as such and stays as strict as before.
        assert_eq!(listed(json!(["tag:sf-prod"])).as_deref(), Some("prod"));
        assert_eq!(
            listed(json!(["tag:sf-test", "tag:prod-db"])).as_deref(),
            Some("prod")
        );
        let overview = |tags: Value| {
            json!({"BackendState":"Running","Peer":{"k":{"HostName":"box","DNSName":"box.example.ts.net.",
                "OS":"linux","Online":true,"Tags":tags}}})
        };
        let refused = Some(false);
        for tags in [
            json!(["tag:sf-prod"]),
            json!(["tag:sf-test", "tag:prod-db"]),
        ] {
            let (available, why) = tailnet(&overview(tags), "box.example.ts.net", Some("linux"));
            assert_eq!(
                (available, why),
                (refused, "Production devices cannot be used for dev.")
            );
        }
        assert_eq!(
            tailnet(
                &overview(json!(["tag:sf-dev"])),
                "box.example.ts.net",
                Some("linux")
            ),
            (refused, crate::runner::boxes::MISSING_TAG)
        );
        assert_eq!(
            tailnet(
                &overview(json!(["tag:sf-test"])),
                "box.example.ts.net",
                Some("windows")
            ),
            (
                refused,
                "Check the approved Tailscale address, operating system, tag:sf-test and server login."
            )
        );
        assert_eq!(
            tailnet(
                &overview(json!(["tag:sf-test"])),
                "box.example.ts.net",
                Some("linux")
            )
            .0,
            Some(true)
        );
    }
    #[test]
    fn only_tailnet_addresses() {
        for ok in [
            "box",
            "box.example.ts.net",
            "100.64.0.7",
            "100.64.0.9",
            "fd7a:115c:a1e0::7",
            "win-dev",
        ] {
            assert!(tailnet_address(ok), "{ok}");
        }
        for no in [
            "",
            "localhost",
            "127.0.0.1",
            "192.0.2.10",
            "100.128.0.1",
            "100.63.0.1",
            "::1",
            "box.example.com",
            "box.example.ts.net.",
            "-oProxy",
            "a b",
            "a;b",
            "1234",
            "box..ts.net",
        ] {
            assert!(!tailnet_address(no), "{no}");
        }
    }
    #[test]
    fn pack_requirements_are_enforced() {
        assert!(validate_packs(&["windows".into()], "linux").is_err());
        assert!(validate_packs(&["revit".into()], "windows").is_err());
        assert!(validate_packs(&["windows".into(), "revit".into()], "windows").is_ok());
        assert!(validate_packs(&["unexpected".into()], "windows").is_err());
    }
}
