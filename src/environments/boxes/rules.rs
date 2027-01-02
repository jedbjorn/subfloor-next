//! The lease rules as plain functions: who may take a box, who goes next,
//! when a lease ends and how a release settles. The database code applies
//! these decisions; it does not make its own.
use serde_json::{Value, json};
use uuid::Uuid;

/// How long the host keeps a lease alive without hearing from its run.
pub const HEARTBEAT_SECONDS: i64 = 60;
/// Time reserved for a release job without an agent run.
pub const MAX_MINUTES: i64 = 1440;

/// Lane 0 is the server owner's, 1 is system upkeep, 2 is every other run.
pub fn lane(login: &str) -> i16 {
    if login == crate::auth::LOCAL { 0 } else { 2 }
}

/// Project roles in chats and builds, including every sprint step.
pub fn may_take(role: &str, kind: &str) -> bool {
    matches!(role, "ADM" | "PLN" | "REV" | "DEV") && matches!(kind, "ask" | "build" | "sprint")
        || role == "OPS" && kind == "ask"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Preparing,
    Held,
    Releasing,
}

impl Phase {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "preparing" => Self::Preparing,
            "held" => Self::Held,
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

pub const ROOM_AFTER_MOVE: u64 = 2 << 30;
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
    pub since: i64,
}

/// The privacy rule: the owner sees project, role, run title, login, reason
/// and when the checkout started. The holder's own project sees role, reason
/// and when it started. Everyone else sees only that another project holds it, and for how
/// long.
pub fn holder(viewer: Viewer, h: &Holder) -> Value {
    match viewer {
        Viewer::Owner => json!({"project":h.project_name,"role":h.role,"title":h.title,
            "login":h.login,"why":h.why,"since":h.since}),
        // A chat's title comes from its first prompt, which stays with its owner.
        Viewer::Project(p) if h.project == Some(p) => json!({"role":h.role,
            "why":h.why,"since":h.since}),
        Viewer::Project(_) => json!({"other":true,"since":h.since}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases_end_with_the_run_heartbeat_or_time() {
        let alive = |phase| Facts {
            phase,
            run_alive: true,
            heartbeat_until: 100.0,
            until: 200.0,
        };
        assert_eq!(verdict(&alive(Phase::Held), 50.0), None);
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
            since: 12,
        };
        let owner = holder(Viewer::Owner, &h);
        assert_eq!(owner["login"], "member@example.test");
        assert_eq!(owner["project"], "Calculator");
        let same = holder(Viewer::Project(mine), &h);
        assert_eq!(same["why"], "install on a clean box");
        assert!(same.get("title").is_none());
        assert!(same.get("login").is_none() && same.get("project").is_none());
        let other = holder(Viewer::Project(Uuid::from_u128(2)), &h);
        assert_eq!(other, json!({"other":true,"since":12}));
    }
}
