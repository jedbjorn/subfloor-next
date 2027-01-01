//! The lease rules as plain functions: who may take a box, who goes next,
//! when a lease ends and how a release settles. The database code applies
//! these decisions; it does not make its own.
use serde_json::{Value, json};
use uuid::Uuid;

/// How long the host keeps a lease alive without hearing from its run.
pub const HEARTBEAT_SECONDS: i64 = 60;
/// A lease never runs past this many minutes from now.
pub const MAX_MINUTES: i64 = 1440;
/// The agent's one cleanup round always gets at least this long.
pub const CLEANUP_MINUTES: i64 = 15;

/// Lane 0 is the server owner's, 1 is system upkeep, 2 is every other run.
pub fn lane(login: &str) -> i16 {
    if login == crate::auth::LOCAL { 0 } else { 2 }
}

/// Every project role, in its own chat and in a sprint's DEV work and
/// verification. Planning, review and conclusion steps never take.
pub fn may_take(role: &str, kind: &str) -> bool {
    matches!(role, "ADM" | "PLN" | "REV" | "DEV") && matches!(kind, "ask" | "build" | "sprint")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Held,
    Cleanup,
    Releasing,
}

impl Phase {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "preparing" => Self::Preparing,
            "held" => Self::Held,
            "cleanup" => Self::Cleanup,
            "releasing" => Self::Releasing,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Released,
    RunEnded,
    Heartbeat,
    Expired,
    Owner,
}

impl Ending {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Released => "released",
            Self::RunEnded => "run_ended",
            Self::Heartbeat => "heartbeat",
            Self::Expired => "expired",
            Self::Owner => "owner",
        }
    }
}

pub struct Facts {
    pub phase: Phase,
    /// The holder's run is still running and not being cancelled.
    pub run_alive: bool,
    pub heartbeat_until: f64,
    pub until: f64,
}

/// Whether the host must end a lease now. Host work in progress (preparing
/// or releasing) is never interrupted by this rule.
pub fn verdict(facts: &Facts, now: f64) -> Option<Ending> {
    match facts.phase {
        Phase::Preparing | Phase::Releasing => None,
        _ if !facts.run_alive => Some(Ending::RunEnded),
        _ if facts.heartbeat_until < now => Some(Ending::Heartbeat),
        _ if facts.until < now => Some(Ending::Expired),
        _ => None,
    }
}

/// What the host does with a lease it finds without a worker, as after a
/// restart: finish preparing it or finish releasing it.
#[derive(Debug, PartialEq, Eq)]
pub enum Resume {
    Prepare,
    Release,
}

pub fn resume(phase: Phase, worked_on_here: bool) -> Option<Resume> {
    match (phase, worked_on_here) {
        (_, true) => None,
        (Phase::Preparing, false) => Some(Resume::Prepare),
        (Phase::Releasing, false) => Some(Resume::Release),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Settle {
    /// Nothing left: the box is free for the next waiter.
    Clean,
    /// Changes go back to the agent that is still holding the box, once.
    ReturnToAgent,
    /// The owner decides: clean up with DevOps or accept as normal.
    NeedsLook,
}

/// A live holder that asked to release gets one round to clean up after
/// itself. A dead, expired or force-released holder cannot, so anything left
/// behind goes straight to the owner.
pub fn settle(changes: bool, credentials: bool, voluntary: bool, round_done: bool) -> Settle {
    if !changes && !credentials {
        Settle::Clean
    } else if !credentials && voluntary && !round_done {
        Settle::ReturnToAgent
    } else {
        Settle::NeedsLook
    }
}

pub const ROOM_AFTER_MOVE: u64 = 2 << 30;
pub const STOP_GRACE: u64 = 10;

const STORES: &[&str] = &[".cargo", ".rustup", ".npm", ".cache", ".local", ".config"];
const SETTINGS: &[&str] = &[
    "/etc/sudoers",
    "/etc/sudoers.d",
    "/etc/pam.d",
    "/etc/ssh",
    ".ssh",
    ".gitconfig",
    ".npmrc",
    ".profile",
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".bash_logout",
    ".zshrc",
    ".zshenv",
    ".zprofile",
    ".zlogin",
];
const SYSTEM_TEMP: &[&str] = &[
    "systemd-private-*",
    "snap-private-tmp",
    ".X11-unix",
    ".X0-lock",
    ".ICE-unix",
    ".XIM-unix",
    ".font-unix",
    ".Test-unix",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clearing {
    Stay,
    Move,
    End,
    DevOps,
    Person,
}

/// Classify the original inventory line, never a redacted display path.
/// A running unit and its boot setting are two independent observations.
pub fn clearing(line: &str, after: &super::transport::Fingerprint) -> Clearing {
    use Clearing::*;
    if line == super::lease::UNKNOWN {
        return End;
    }
    if line == super::snapshot::SUDO || line.starts_with("saved credential: ") {
        return Person;
    }
    let Some((change, item)) = line.split_once(": ") else {
        return DevOps;
    };
    let Some((kind, verb @ ("added" | "changed" | "removed"))) = change.rsplit_once(' ') else {
        return DevOps;
    };
    match (kind, verb) {
        ("package" | "container image" | "container volume", _) => Stay,
        ("container" | "listening port", "removed") => Stay,
        ("container" | "listening port", "added") => End,
        ("unit", "removed") if item.ends_with(" running") => Stay,
        ("unit", "added") if item.starts_with("user ") && item.ends_with(" running") => End,
        ("unit", "added")
            if item.strip_suffix(" running").is_some_and(|unit| {
                after
                    .get("unit")
                    .is_some_and(|units| units.contains(&format!("{unit} enabled")))
            }) =>
        {
            Stay
        }
        ("path", _) => path_rule(item, verb, super::transport::home(after)),
        _ => DevOps,
    }
}

fn path_rule(path: &str, verb: &str, home: Option<&str>) -> Clearing {
    use Clearing::*;
    let Some((parent, name)) = path.rsplit_once('/') else {
        return DevOps;
    };
    let in_home = Some(parent) == home || matches!(parent, "/root" | "/var/root");
    if SETTINGS
        .iter()
        .any(|entry| std::path::Path::new(path).starts_with(entry))
        || (in_home && SETTINGS.contains(&name))
    {
        return DevOps;
    }
    if in_home && STORES.contains(&name) {
        return Stay;
    }
    if matches!(parent, "/tmp" | "/var/tmp") && !in_home {
        let system = SYSTEM_TEMP.iter().any(|entry| {
            entry
                .strip_suffix('*')
                .map_or(name == *entry, |prefix| name.starts_with(prefix))
        });
        return if system || verb == "removed" {
            Stay
        } else {
            Move
        };
    }
    if in_home || matches!(parent, "/srv" | "/var/local") {
        return match verb {
            "added" => Move,
            "removed" => Stay,
            _ => DevOps,
        };
    }
    // Some package records are reported below the top directory.
    if ["/etc/", "/opt/", "/usr/local/", "/var/cache/", "/var/lib/"]
        .iter()
        .any(|root| path.starts_with(root))
    {
        return Stay;
    }
    DevOps
}

/// Who is looking at a box's holder.
#[derive(Clone, Copy, Debug)]
pub enum Viewer {
    Owner,
    Project(Uuid),
}

pub struct Holder<'a> {
    pub project: Option<Uuid>,
    pub project_name: &'a str,
    pub role: &'a str,
    pub title: &'a str,
    pub login: &'a str,
    pub why: &'a str,
    pub minutes_left: i64,
}

/// The privacy rule: the owner sees project, role, run title, login, reason
/// and time left. The holder's own project sees role, title, reason and time
/// left. Everyone else sees only that another project holds it, and for how
/// long.
pub fn holder(viewer: Viewer, h: &Holder) -> Value {
    match viewer {
        Viewer::Owner => json!({"project":h.project_name,"role":h.role,"title":h.title,
            "login":h.login,"why":h.why,"minutes_left":h.minutes_left}),
        // A chat's title comes from its first prompt, which stays with its owner.
        Viewer::Project(p) if h.project == Some(p) => json!({"role":h.role,
            "why":h.why,"minutes_left":h.minutes_left}),
        Viewer::Project(_) => json!({"other":true,"minutes_left":h.minutes_left}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_inventory_has_one_disposition_per_line() {
        use Clearing::*;
        let fp = super::super::transport::parse(
            "os\thome=/home/test\nunit\tssh.service enabled\ndone\tok\n",
        )
        .unwrap();
        for (line, expected) in [
            ("saved credential: /home/test/.config/gh/hosts.yml", Person),
            (super::super::snapshot::SUDO, Person),
            (super::super::lease::UNKNOWN, End),
            ("The pre-run inventory is missing.", DevOps),
            (
                "Check that Tailscale starts automatically at boot for unattended access.",
                DevOps,
            ),
            ("Private copies remain", DevOps),
            ("package added: gcc 1", Stay),
            ("package changed: gcc 1 → gcc 2", Stay),
            ("package removed: gcc 2", Stay),
            ("container image added: example", Stay),
            ("container volume removed: data", Stay),
            ("container added: example", End),
            ("container removed: example", Stay),
            ("listening port added: tcp :22", End),
            ("listening port removed: tcp :22", Stay),
            ("unit added: ssh.service running", Stay),
            ("unit added: ssh.service enabled", DevOps),
            ("unit removed: ssh.service enabled", DevOps),
            ("unit added: other.service running", DevOps),
            ("unit removed: other.service running", Stay),
            ("unit added: user a.service running", End),
            ("unit removed: user a.service running", Stay),
            ("user changed: tester", DevOps),
            ("group added: demo", DevOps),
            ("cron removed: job", DevOps),
            ("tailscale serve added: setting", DevOps),
            ("path changed: /home/test/.cargo", Stay),
            ("path added: /root/.config", Stay),
            ("path removed: /var/root/.ssh", DevOps),
            ("path added: /etc/ssh", DevOps),
            ("path changed: /home/test/.npmrc", DevOps),
            ("path added: /root/.profile", DevOps),
            ("path changed: /etc/sudoers.d", DevOps),
            ("path added: /etc/sudoers.d-old", Stay),
            ("path added: /home/test/.other", Move),
            ("path changed: /home/test/Library", DevOps),
            ("path removed: /root/old", Stay),
            ("path changed: /tmp/dir", Move),
            ("path added: /var/tmp/.X11-unix", Stay),
            ("path changed: /tmp/systemd-private-test", Stay),
            ("path removed: /tmp/old", Stay),
            ("path changed: /srv/data", DevOps),
            ("path added: /var/local/data", Move),
            ("path removed: /srv/data", Stay),
            ("path changed: /var/lib/dpkg/status", Stay),
            ("path added: /opt/app", Stay),
            ("path removed: /var/cache/example", Stay),
            ("path changed: /usr/local/bin", Stay),
            ("path added: /unknown/file", DevOps),
            ("future added: example", DevOps),
        ] {
            assert_eq!(clearing(line, &fp), expected, "{line}");
        }
    }

    #[test]
    fn leases_end_with_the_run_heartbeat_or_time() {
        let alive = |phase| Facts {
            phase,
            run_alive: true,
            heartbeat_until: 100.0,
            until: 200.0,
        };
        assert_eq!(verdict(&alive(Phase::Held), 50.0), None);
        assert_eq!(verdict(&alive(Phase::Cleanup), 50.0), None);
        assert_eq!(verdict(&alive(Phase::Held), 150.0), Some(Ending::Heartbeat));
        let fresh = Facts {
            heartbeat_until: 1000.0,
            ..alive(Phase::Held)
        };
        assert_eq!(verdict(&fresh, 250.0), Some(Ending::Expired));
        let dead = Facts {
            run_alive: false,
            ..alive(Phase::Held)
        };
        assert_eq!(verdict(&dead, 50.0), Some(Ending::RunEnded));
        // Host work in progress is never cut short by these rules.
        for phase in [Phase::Preparing, Phase::Releasing] {
            let busy = Facts {
                run_alive: false,
                ..alive(phase)
            };
            assert_eq!(verdict(&busy, 1e9), None);
        }
    }

    #[test]
    fn restart_resumes_host_work_once() {
        assert_eq!(resume(Phase::Preparing, false), Some(Resume::Prepare));
        assert_eq!(resume(Phase::Releasing, false), Some(Resume::Release));
        assert_eq!(resume(Phase::Releasing, true), None);
        assert_eq!(resume(Phase::Held, false), None);
        assert_eq!(resume(Phase::Cleanup, false), None);
    }

    #[test]
    fn release_settles_once_then_goes_to_the_owner() {
        assert_eq!(settle(false, false, true, false), Settle::Clean);
        assert_eq!(settle(false, false, false, true), Settle::Clean);
        assert_eq!(settle(true, false, true, false), Settle::ReturnToAgent);
        assert_eq!(settle(false, true, true, false), Settle::NeedsLook);
        assert_eq!(settle(true, false, true, true), Settle::NeedsLook);
        assert_eq!(settle(true, false, false, false), Settle::NeedsLook);
        assert_eq!(settle(false, true, false, false), Settle::NeedsLook);
    }

    #[test]
    fn project_roles_take_and_steps_do_not() {
        for role in ["ADM", "PLN", "REV", "DEV"] {
            assert!(
                ["ask", "build", "sprint"]
                    .iter()
                    .all(|kind| may_take(role, kind))
            );
        }
        for (role, kind) in [
            ("REV", "review"),
            ("PLN", "review"),
            ("OPS", "build"),
            ("DEV", "research"),
        ] {
            assert!(!may_take(role, kind), "{role} {kind}");
        }
    }

    #[test]
    fn holders_follow_the_privacy_rule() {
        let mine = Uuid::from_u128(1);
        let h = Holder {
            project: Some(mine),
            project_name: "Calculator",
            role: "DEV",
            title: "Installer test",
            login: "member@example.test",
            why: "install on a clean box",
            minutes_left: 12,
        };
        let owner = holder(Viewer::Owner, &h);
        assert_eq!(owner["login"], "member@example.test");
        assert_eq!(owner["project"], "Calculator");
        let same = holder(Viewer::Project(mine), &h);
        assert_eq!(same["why"], "install on a clean box");
        assert!(same.get("title").is_none());
        assert!(same.get("login").is_none() && same.get("project").is_none());
        let other = holder(Viewer::Project(Uuid::from_u128(2)), &h);
        assert_eq!(other, json!({"other":true,"minutes_left":12}));
    }
}
