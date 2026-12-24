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

#[derive(Clone, Debug)]
pub struct Waiter {
    pub id: Uuid,
    pub machine: Uuid,
    pub lane: i16,
    /// Seconds since the epoch, with sub-second order preserved.
    pub created: f64,
}

fn order(a: &Waiter, b: &Waiter) -> std::cmp::Ordering {
    (a.lane, a.created, a.id)
        .partial_cmp(&(b.lane, b.created, b.id))
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// Waiters for one box in the order they will get it.
pub fn ordered(machine: Uuid, waiters: &[Waiter]) -> Vec<&Waiter> {
    let mut mine: Vec<_> = waiters.iter().filter(|w| w.machine == machine).collect();
    mine.sort_by(|a, b| order(a, b));
    mine
}

/// One-based position of a waiter on its box, or None.
pub fn position(waiters: &[Waiter], id: Uuid) -> Option<usize> {
    let me = waiters.iter().find(|w| w.id == id)?;
    ordered(me.machine, waiters)
        .iter()
        .position(|w| w.id == id)
        .map(|i| i + 1)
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
    } else if voluntary && !round_done {
        Settle::ReturnToAgent
    } else {
        Settle::NeedsLook
    }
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

    fn waiter(machine: Uuid, lane: i16, created: f64, n: u128) -> Waiter {
        Waiter {
            id: Uuid::from_u128(n),
            machine,
            lane,
            created,
        }
    }

    #[test]
    fn queue_is_fifo_with_the_owner_lane_first() {
        let a = Uuid::from_u128(100);
        let b = Uuid::from_u128(200);
        let waiters = vec![
            waiter(a, 2, 10.0, 1),
            waiter(a, 2, 5.0, 2),
            waiter(b, 2, 1.0, 3),
            waiter(a, 0, 20.0, 4),
            waiter(a, 1, 15.0, 5),
            waiter(a, 2, 5.0, 6),
        ];
        let ids: Vec<_> = ordered(a, &waiters)
            .iter()
            .map(|w| w.id.as_u128())
            .collect();
        // Owner lane first, then upkeep, then runs by arrival; ties by ID.
        assert_eq!(ids, vec![4, 5, 2, 6, 1]);
        assert_eq!(position(&waiters, Uuid::from_u128(1)), Some(5));
        assert_eq!(position(&waiters, Uuid::from_u128(3)), Some(1));
        assert_eq!(position(&waiters, Uuid::from_u128(9)), None);
        assert_eq!(lane(crate::auth::LOCAL), 0);
        assert_eq!(lane("member@example.test"), 2);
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
        assert_eq!(settle(false, true, true, false), Settle::ReturnToAgent);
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
