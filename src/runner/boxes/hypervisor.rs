//! The snapshot operations the server runs on a test box's VM. The set is
//! fixed. Every name on a command line is a validated domain the owner picked
//! from the live list, a snapshot the owner picked from the live list, or a
//! name the server made itself. No model text reaches a hypervisor, and no
//! command passes through a shell.
//!
//! Each operation reports done, refused or unknown. Unknown means the server
//! cannot tell whether the change happened (the call timed out, was killed or
//! lost its connection). Callers surface it and never retry it on their own.
use crate::runner::process::{self, ProcessGroup};
use std::{future::Future, path::PathBuf, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, time::timeout};
use uuid::Uuid;

/// The local hypervisor is always this connection, never a configured URI.
const URI: &str = "qemu:///system";

fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c))
}

/// A libvirt domain name. Starts with a letter or digit, so it can never be
/// read as an option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Domain(String);
impl Domain {
    pub fn parse(name: &str) -> Option<Self> {
        valid_name(name).then(|| Self(name.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A snapshot name, validated like a domain name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot(String);
impl Snapshot {
    pub fn parse(name: &str) -> Option<Self> {
        valid_name(name).then(|| Self(name.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Whether the server's own naming made this name.
    pub fn server_owned(&self) -> bool {
        Owned::parse(&self.0).is_some()
    }
}

fn number(text: &str) -> bool {
    (1..=9).contains(&text.len())
        && !text.starts_with('0')
        && text.bytes().all(|c| c.is_ascii_digit())
}
fn hex8(text: &str) -> bool {
    text.len() == 8
        && text
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// A snapshot the server made: `sf-fresh-<gen>`, `sf-ready-<project8>-<gen>`
/// or `sf-scratch-<lease8>`. Only these can be created or deleted, so an
/// adopted snapshot (the recovery image) can never be either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owned(Snapshot);
impl Owned {
    pub fn fresh(generation: u32) -> Self {
        Self(Snapshot(format!("sf-fresh-{}", generation.max(1))))
    }
    pub fn ready(project: Uuid, generation: u32) -> Self {
        let id = project.simple().to_string();
        Self(Snapshot(format!(
            "sf-ready-{}-{}",
            &id[..8],
            generation.max(1)
        )))
    }
    pub fn parse(name: &str) -> Option<Self> {
        let rest = name.strip_prefix("sf-")?;
        let ok = if let Some(n) = rest.strip_prefix("fresh-") {
            number(n)
        } else if let Some(r) = rest.strip_prefix("ready-") {
            r.split_once('-').is_some_and(|(p, n)| hex8(p) && number(n))
        } else if let Some(s) = rest.strip_prefix("scratch-") {
            hex8(s)
        } else {
            false
        };
        ok.then(|| Self(Snapshot(name.to_owned())))
    }
    /// The generation of a Fresh image's name, or of `ready`'s Ready image.
    pub fn generation(name: &str, ready: Option<Uuid>) -> Option<u32> {
        Self::parse(name)?;
        let prefix = match ready {
            Some(project) => format!("sf-ready-{}-", &project.simple().to_string()[..8]),
            None => "sf-fresh-".into(),
        };
        name.strip_prefix(&prefix)?.parse().ok()
    }
    pub fn snapshot(&self) -> &Snapshot {
        &self.0
    }
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Running,
    Off,
    Paused,
    Other,
}
impl Power {
    fn parse(text: &str) -> Self {
        match text.trim() {
            "running" | "idle" | "in shutdown" => Self::Running,
            "shut off" => Self::Off,
            "paused" | "pmsuspended" => Self::Paused,
            _ => Self::Other,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Off => "off",
            Self::Paused => "paused",
            Self::Other => "unknown",
        }
    }
}

/// What the server reads about one snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// Taken with the VM shut off: no memory state.
    pub offline: bool,
    /// Every disk is an internal qcow2 snapshot.
    pub internal: bool,
    /// Seconds since the epoch.
    pub created: Option<i64>,
}

/// What tells one VM from another, and the memory it takes. A VM is also
/// found by its UUID in place of its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub name: Domain,
    pub uuid: Uuid,
    pub memory_mb: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome<T> {
    Done(T),
    /// The hypervisor said no. Nothing changed.
    Refused,
    /// The server cannot tell whether anything changed.
    Unknown,
}

/// One fixed operation set: this server's own libvirt. A remote VM host,
/// if a later slice needs one, is designed then.
pub trait Hypervisor {
    fn domains(&self) -> impl Future<Output = Outcome<Vec<String>>> + Send;
    fn state(&self, domain: &Domain) -> impl Future<Output = Outcome<Power>> + Send;
    fn facts(&self, domain: &Domain) -> impl Future<Output = Outcome<Facts>> + Send;
    fn start(&self, domain: &Domain) -> impl Future<Output = Outcome<()>> + Send;
    /// Ask the guest to shut down and wait up to `wait`. Done(true) when it
    /// is off; Done(false) when it is still running after the wait.
    fn shutdown(
        &self,
        domain: &Domain,
        wait: Duration,
    ) -> impl Future<Output = Outcome<bool>> + Send;
    /// Power off at once. Only used on a box that is being reverted anyway.
    fn destroy(&self, domain: &Domain) -> impl Future<Output = Outcome<()>> + Send;
    fn snapshots(&self, domain: &Domain) -> impl Future<Output = Outcome<Vec<String>>> + Send;
    fn info(
        &self,
        domain: &Domain,
        snapshot: &Snapshot,
    ) -> impl Future<Output = Outcome<Info>> + Send;
    /// An offline internal snapshot under a server-made name. Refused while
    /// the VM runs: live snapshots are not attempted.
    fn create(&self, domain: &Domain, name: &Owned) -> impl Future<Output = Outcome<()>> + Send;
    fn revert(
        &self,
        domain: &Domain,
        snapshot: &Snapshot,
    ) -> impl Future<Output = Outcome<()>> + Send;
    fn delete(&self, domain: &Domain, name: &Owned) -> impl Future<Output = Outcome<()>> + Send;
}

/// The hypervisor behind one test box.
pub enum Provider {
    LibvirtLocal(LibvirtLocal),
}

impl Provider {
    /// The provider for a box's hypervisor record: this server's own
    /// libvirt, or nothing yet for any other host.
    pub fn for_box(hypervisor: Uuid) -> Option<Self> {
        (hypervisor == crate::environments::HERE).then(|| Self::LibvirtLocal(LibvirtLocal::new()))
    }
}

macro_rules! dispatch {
    ($self:ident, $p:ident => $call:expr) => {
        match $self {
            Provider::LibvirtLocal($p) => $call.await,
        }
    };
}

impl Hypervisor for Provider {
    async fn domains(&self) -> Outcome<Vec<String>> {
        dispatch!(self, p => p.domains())
    }
    async fn state(&self, domain: &Domain) -> Outcome<Power> {
        dispatch!(self, p => p.state(domain))
    }
    async fn facts(&self, domain: &Domain) -> Outcome<Facts> {
        dispatch!(self, p => p.facts(domain))
    }
    async fn start(&self, domain: &Domain) -> Outcome<()> {
        dispatch!(self, p => p.start(domain))
    }
    async fn shutdown(&self, domain: &Domain, wait: Duration) -> Outcome<bool> {
        dispatch!(self, p => p.shutdown(domain, wait))
    }
    async fn destroy(&self, domain: &Domain) -> Outcome<()> {
        dispatch!(self, p => p.destroy(domain))
    }
    async fn snapshots(&self, domain: &Domain) -> Outcome<Vec<String>> {
        dispatch!(self, p => p.snapshots(domain))
    }
    async fn info(&self, domain: &Domain, snapshot: &Snapshot) -> Outcome<Info> {
        dispatch!(self, p => p.info(domain, snapshot))
    }
    async fn create(&self, domain: &Domain, name: &Owned) -> Outcome<()> {
        dispatch!(self, p => p.create(domain, name))
    }
    async fn revert(&self, domain: &Domain, snapshot: &Snapshot) -> Outcome<()> {
        dispatch!(self, p => p.revert(domain, snapshot))
    }
    async fn delete(&self, domain: &Domain, name: &Owned) -> Outcome<()> {
        dispatch!(self, p => p.delete(domain, name))
    }
}

/// Time bounds for one call. Tests shorten them.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub read: Duration,
    pub change: Duration,
    pub poll: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            read: Duration::from_secs(15),
            change: Duration::from_secs(120),
            poll: Duration::from_secs(2),
        }
    }
}

/// `virsh -c qemu:///system` as the server's own account.
pub struct LibvirtLocal {
    program: PathBuf,
    limits: Limits,
}

/// The operations as data, so the argument list is built in one place.
enum Op<'a> {
    Domains,
    State(&'a Domain),
    Facts(&'a Domain),
    Start(&'a Domain),
    Shutdown(&'a Domain),
    Destroy(&'a Domain),
    Snapshots(&'a Domain),
    Info(&'a Domain, &'a Snapshot),
    Create(&'a Domain, &'a Owned),
    Revert(&'a Domain, &'a Snapshot),
    Delete(&'a Domain, &'a Owned),
}

impl Op<'_> {
    /// Separate arguments, no shell. Values only ever follow their option.
    fn argv(&self) -> Vec<String> {
        let mut argv: Vec<String> = vec!["-c".into(), URI.into()];
        let words: Vec<&str> = match self {
            Op::Domains => vec!["list", "--all", "--name"],
            Op::State(d) => vec!["domstate", "--domain", d.as_str()],
            Op::Facts(d) => vec!["dumpxml", "--domain", d.as_str()],
            Op::Start(d) => vec!["start", "--domain", d.as_str()],
            Op::Shutdown(d) => vec!["shutdown", "--domain", d.as_str()],
            Op::Destroy(d) => vec!["destroy", "--domain", d.as_str()],
            Op::Snapshots(d) => vec!["snapshot-list", "--domain", d.as_str(), "--name"],
            Op::Info(d, s) => vec![
                "snapshot-dumpxml",
                "--domain",
                d.as_str(),
                "--snapshotname",
                s.as_str(),
            ],
            Op::Create(d, s) => vec![
                "snapshot-create-as",
                "--domain",
                d.as_str(),
                "--name",
                s.as_str(),
                "--atomic",
            ],
            Op::Revert(d, s) => vec![
                "snapshot-revert",
                "--domain",
                d.as_str(),
                "--snapshotname",
                s.as_str(),
            ],
            Op::Delete(d, s) => vec![
                "snapshot-delete",
                "--domain",
                d.as_str(),
                "--snapshotname",
                s.as_str(),
            ],
        };
        argv.extend(words.into_iter().map(String::from));
        argv
    }
    fn changes(&self) -> bool {
        !matches!(
            self,
            Op::Domains | Op::State(_) | Op::Facts(_) | Op::Snapshots(_) | Op::Info(..)
        )
    }
}

/// libvirt's messages for a client that lost the daemon mid-call. The call
/// may have finished on the other side.
const LOST: &[&str] = &[
    "Disconnected from",
    "end of file while reading data",
    "Cannot recv data",
    "Cannot write data",
    "Broken pipe",
    "Connection reset by peer",
    "operation timed out",
    "Timed out during operation",
];

fn classify(code: Option<i32>, stderr: &str) -> Outcome<()> {
    match code {
        Some(0) => Outcome::Done(()),
        // Killed by a signal: the client died, the daemon may not have.
        None => Outcome::Unknown,
        Some(_) if LOST.iter().any(|p| stderr.contains(p)) => Outcome::Unknown,
        Some(_) => Outcome::Refused,
    }
}

impl LibvirtLocal {
    pub fn new() -> Self {
        // The server reads and shuts down VMs by itself. A test or scratch
        // server without a stand-in must never reach this computer's own.
        let own = if cfg!(test) || crate::instance::asked() {
            "/bin/false"
        } else {
            "/usr/bin/virsh"
        };
        Self::with(
            super::super::dev::program("SF_VIRSH", own),
            Limits::default(),
        )
    }
    pub fn with(program: PathBuf, limits: Limits) -> Self {
        Self { program, limits }
    }

    async fn call(&self, op: Op<'_>) -> Outcome<String> {
        let limit = if op.changes() {
            self.limits.change
        } else {
            self.limits.read
        };
        let mut cmd = process::command(&self.program, std::path::Path::new("/"));
        cmd.args(op.argv())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let Ok(mut child) = cmd.spawn() else {
            // Nothing ran.
            return Outcome::Refused;
        };
        let Some(pid) = child.id() else {
            return Outcome::Unknown;
        };
        let _group = ProcessGroup(pid as i32);
        let (Some(mut out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else {
            return Outcome::Unknown;
        };
        let work = async {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let mut out = (&mut out).take(1024 * 1024);
            let mut err = (&mut err).take(64 * 1024);
            let (a, b, status) = tokio::join!(
                out.read_to_end(&mut stdout),
                err.read_to_end(&mut stderr),
                child.wait()
            );
            (a.and(b).and(status), stdout, stderr)
        };
        let Ok((status, stdout, stderr)) = timeout(limit, work).await else {
            return Outcome::Unknown;
        };
        let Ok(status) = status else {
            return Outcome::Unknown;
        };
        let stderr = String::from_utf8_lossy(&stderr);
        match classify(status.code(), &stderr) {
            Outcome::Done(()) => match String::from_utf8(stdout) {
                Ok(text) => Outcome::Done(text),
                Err(_) if op.changes() => Outcome::Done(String::new()),
                Err(_) => Outcome::Refused,
            },
            Outcome::Refused => {
                // Server log only; never shown to a browser or an agent.
                eprintln!("virsh refused an operation: {}", first_line(&stderr));
                Outcome::Refused
            }
            Outcome::Unknown => Outcome::Unknown,
        }
    }

    async fn unit(&self, op: Op<'_>) -> Outcome<()> {
        match self.call(op).await {
            Outcome::Done(_) => Outcome::Done(()),
            Outcome::Refused => Outcome::Refused,
            Outcome::Unknown => Outcome::Unknown,
        }
    }
}

impl Default for LibvirtLocal {
    fn default() -> Self {
        Self::new()
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

fn names(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

fn element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&format!("</{tag}>"))? + start;
    Some(xml[start..end].trim())
}

/// Read a VM's identity and memory from `dumpxml`, which counts in KiB.
pub fn parse_facts(xml: &str) -> Option<Facts> {
    let memory = &xml[xml.find("<memory")?..];
    let (tag, rest) = memory.split_once('>')?;
    if tag.contains("unit=") && !tag.contains("KiB") {
        return None;
    }
    Some(Facts {
        name: Domain::parse(element(xml, "name")?)?,
        uuid: Uuid::parse_str(element(xml, "uuid")?).ok()?,
        memory_mb: rest.split('<').next()?.trim().parse::<u64>().ok()? / 1024,
    })
}

/// Read the facts the server needs from `snapshot-dumpxml`. Only the
/// snapshot's own `<disks>` list counts, not the domain definition inside.
pub fn parse_info(xml: &str) -> Option<Info> {
    let end = ["<domain ", "<domain>"]
        .iter()
        .filter_map(|tag| xml.find(tag))
        .min()
        .unwrap_or(xml.len());
    let head = &xml[..end];
    let state = element(head, "state")?;
    let created = element(head, "creationTime").and_then(|t| t.parse().ok());
    let disks = element(head, "disks").unwrap_or("");
    let kinds: Vec<&str> = disks
        .split("<disk ")
        .skip(1)
        .filter_map(|d| {
            let at = d.find("snapshot=")? + "snapshot=".len();
            let quote = d[at..].chars().next()?;
            let rest = &d[at + 1..];
            Some(&rest[..rest.find(quote)?])
        })
        .collect();
    let internal =
        kinds.contains(&"internal") && kinds.iter().all(|k| matches!(*k, "internal" | "no"));
    let memory_free = !head.contains("<memory snapshot='internal'")
        && !head.contains("<memory snapshot=\"internal\"")
        && !head.contains("<memory snapshot='external'")
        && !head.contains("<memory snapshot=\"external\"");
    Some(Info {
        offline: state == "shutoff" && memory_free,
        internal,
        created,
    })
}

impl Hypervisor for LibvirtLocal {
    async fn domains(&self) -> Outcome<Vec<String>> {
        match self.call(Op::Domains).await {
            Outcome::Done(text) => Outcome::Done(names(&text)),
            Outcome::Refused => Outcome::Refused,
            Outcome::Unknown => Outcome::Unknown,
        }
    }

    async fn state(&self, domain: &Domain) -> Outcome<Power> {
        match self.call(Op::State(domain)).await {
            Outcome::Done(text) => Outcome::Done(Power::parse(&text)),
            Outcome::Refused => Outcome::Refused,
            Outcome::Unknown => Outcome::Unknown,
        }
    }

    async fn facts(&self, domain: &Domain) -> Outcome<Facts> {
        match self.call(Op::Facts(domain)).await {
            Outcome::Done(xml) => parse_facts(&xml).map_or(Outcome::Refused, Outcome::Done),
            Outcome::Refused => Outcome::Refused,
            Outcome::Unknown => Outcome::Unknown,
        }
    }

    async fn start(&self, domain: &Domain) -> Outcome<()> {
        self.unit(Op::Start(domain)).await
    }

    async fn shutdown(&self, domain: &Domain, wait: Duration) -> Outcome<bool> {
        match self.state(domain).await {
            Outcome::Done(Power::Off) => return Outcome::Done(true),
            Outcome::Done(_) => {}
            other => return map(other),
        }
        match self.unit(Op::Shutdown(domain)).await {
            Outcome::Done(()) => {}
            Outcome::Refused => {
                // The guest may have gone off by itself between the calls.
                return match self.state(domain).await {
                    Outcome::Done(Power::Off) => Outcome::Done(true),
                    _ => Outcome::Refused,
                };
            }
            Outcome::Unknown => return Outcome::Unknown,
        }
        let until = tokio::time::Instant::now() + wait;
        loop {
            match self.state(domain).await {
                Outcome::Done(Power::Off) => return Outcome::Done(true),
                Outcome::Done(_) => {}
                // The shutdown was accepted; its result is now unreadable.
                _ => return Outcome::Unknown,
            }
            if tokio::time::Instant::now() >= until {
                return Outcome::Done(false);
            }
            tokio::time::sleep(self.limits.poll).await;
        }
    }

    async fn destroy(&self, domain: &Domain) -> Outcome<()> {
        self.unit(Op::Destroy(domain)).await
    }

    async fn snapshots(&self, domain: &Domain) -> Outcome<Vec<String>> {
        match self.call(Op::Snapshots(domain)).await {
            Outcome::Done(text) => Outcome::Done(names(&text)),
            Outcome::Refused => Outcome::Refused,
            Outcome::Unknown => Outcome::Unknown,
        }
    }

    async fn info(&self, domain: &Domain, snapshot: &Snapshot) -> Outcome<Info> {
        match self.call(Op::Info(domain, snapshot)).await {
            Outcome::Done(xml) => parse_info(&xml).map_or(Outcome::Refused, Outcome::Done),
            Outcome::Refused => Outcome::Refused,
            Outcome::Unknown => Outcome::Unknown,
        }
    }

    async fn create(&self, domain: &Domain, name: &Owned) -> Outcome<()> {
        match self.state(domain).await {
            Outcome::Done(Power::Off) => self.unit(Op::Create(domain, name)).await,
            // Never a live snapshot.
            Outcome::Done(_) | Outcome::Refused => Outcome::Refused,
            Outcome::Unknown => Outcome::Unknown,
        }
    }

    async fn revert(&self, domain: &Domain, snapshot: &Snapshot) -> Outcome<()> {
        self.unit(Op::Revert(domain, snapshot)).await
    }

    async fn delete(&self, domain: &Domain, name: &Owned) -> Outcome<()> {
        self.unit(Op::Delete(domain, name)).await
    }
}

fn map<T, U>(outcome: Outcome<T>) -> Outcome<U> {
    match outcome {
        Outcome::Done(_) | Outcome::Refused => Outcome::Refused,
        Outcome::Unknown => Outcome::Unknown,
    }
}

#[cfg(test)]
mod tests;
