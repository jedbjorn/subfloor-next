//! Chat compaction, after v1 (Feature #95). The host never writes a summary:
//! it asks each harness to compact its own native session.
//!
//! - At launch the harness gets its auto-compact limit: Claude Code
//!   `--autocompact 500000` where the model has room (smaller windows keep
//!   Claude Code's own automatic compaction), Codex
//!   `model_auto_compact_token_limit = 500000`. OpenCode takes no such limit:
//!   it compacts by itself near the model's window, and the host at 500000.
//! - After a turn that ended at or above that limit without the harness
//!   compacting, the host queues one compaction as a backstop.
//! - A large chat (125k+) that has gone quiet is compacted shortly before its
//!   provider's prompt cache expires, never after: by then compacting costs a
//!   full uncached read. [`IDLE_AUTO`] turns this into a nudge only.
//! - The operator can press Compact.
//!
//! Every compaction is a host-issued run on the chat's own session, admitted
//! by the scheduler like a turn (one per chat), and recorded with its sizes,
//! cause and usage. The numbers below are fixed: there are no settings.
mod api;
mod run;
mod status;

pub(crate) use api::routes;
pub(crate) use run::{claim, execute, recover, sweep};
pub(crate) use status::admissions;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

/// The shared size limit; smaller windows stay under harness control.
pub(crate) const TRIGGER: i64 = 500_000;
/// Large enough that compacting before the cache expires pays off.
pub(crate) const LARGE: i64 = 125_000;
/// The host never suggests or runs a compaction below this size: the model
/// reads its way back to about this much anyway.
pub(crate) const FLOOR: i64 = 100_000;
/// Compact a large idle chat on its own before the cache expires. `false`
/// keeps only the nudge above the composer.
pub(crate) const IDLE_AUTO: bool = true;
/// What a model switch replays of the chat: operator messages and final
/// answers, newest first, within this many bytes.
pub(crate) const HISTORY_BYTES: i32 = 256 * 1024;

/// The prompt cache life in minutes, as v1 measured it per harness. OpenCode's
/// depends on the provider behind it, so it has none and no idle compaction.
pub(crate) fn cache_minutes(provider: &str) -> Option<i64> {
    match provider {
        "claude" => Some(60),
        "codex" => Some(45),
        _ => None,
    }
}

/// How long a chat is quiet before the idle compaction, in minutes.
pub(crate) fn idle_minutes(provider: &str) -> Option<i64> {
    match provider {
        "claude" => Some(50),
        "codex" => Some(25),
        _ => None,
    }
}

/// Whether work that comes back after a wait goes on in its own session: the
/// provider still has it in its cache and it is small. Else a fresh session
/// with a brief costs less and reads better. A provider without a known
/// cache life gets the shortest one, an unknown size counts as small.
pub(crate) fn same_session(provider: &str, idle_seconds: i64, tokens: Option<i64>) -> bool {
    let minutes = idle_minutes(provider)
        .or(idle_minutes("codex"))
        .unwrap_or_default();
    idle_seconds < minutes * 60 && tokens.is_none_or(|tokens| tokens < LARGE)
}

/// The size at which `provider` compacts a chat whose model reported
/// `window`, or None when the harness keeps its own automatic behaviour.
pub(crate) fn limit(provider: &str, window: Option<i64>) -> Option<i64> {
    match provider {
        "claude" | "opencode" => window.filter(|w| *w >= TRIGGER).map(|_| TRIGGER),
        "codex" => Some(TRIGGER),
        _ => None,
    }
}

/// Whether the host can ask `provider` to compact a session now.
pub(crate) fn manual(provider: &str) -> bool {
    matches!(provider, "claude" | "codex" | "opencode")
}

/// The line added to the first request after a compaction. It goes into the
/// turn's changing part, never the session's fixed prefix, so the native
/// session and its fingerprint stay the same.
pub(crate) const REGROUND: &str = "Your context was compacted since your last reply. Before you answer, re-read what you need from project_records and the checkout.\n";

/// One turn's context readings, as the harness reported them.
#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Reading {
    /// The input side of the last top-level model request: uncached input,
    /// cache reads and cache writes.
    pub context: Option<i64>,
    pub cached: Option<i64>,
    pub cache_write: Option<i64>,
    pub window: Option<i64>,
    /// Compactions the harness made by itself during the turn.
    pub compactions: Vec<Compacted>,
    /// A Codex compaction item still waiting for its size after.
    pub(crate) open: Option<Compacted>,
    pub(crate) open_done: bool,
}

#[derive(Debug, Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Compacted {
    pub before: Option<i64>,
    pub after: Option<i64>,
}

/// The windows models reported, keyed by provider and the model as chosen
/// (empty for the default), so a launch can pick its limit.
static WINDOWS: LazyLock<Mutex<HashMap<(String, String), i64>>> = LazyLock::new(Mutex::default);

pub(crate) fn window(provider: &str, model: Option<&str>) -> Option<i64> {
    WINDOWS
        .lock()
        .expect("context windows")
        .get(&(provider.to_owned(), model.unwrap_or_default().to_owned()))
        .copied()
}

pub(crate) fn learn(provider: &str, model: Option<&str>, window: i64) {
    if window > 0 {
        WINDOWS.lock().expect("context windows").insert(
            (provider.to_owned(), model.unwrap_or_default().to_owned()),
            window,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_small_warm_session_goes_on() {
        assert!(same_session("claude", 49 * 60, Some(124_999)));
        assert!(!same_session("claude", 50 * 60, Some(1000)));
        assert!(same_session("codex", 24 * 60, None));
        assert!(!same_session("codex", 25 * 60, None));
        assert!(!same_session("codex", 0, Some(125_000)));
        assert!(!same_session("opencode", 25 * 60, None));
    }

    #[test]
    fn limits_follow_the_harness_and_window() {
        assert_eq!(limit("claude", Some(1_000_000)), Some(500_000));
        assert_eq!(limit("claude", Some(200_000)), None);
        assert_eq!(limit("claude", None), None);
        assert_eq!(limit("codex", None), Some(500_000));
        assert_eq!(limit("opencode", Some(1_000_000)), Some(500_000));
        assert_eq!(
            (cache_minutes("claude"), idle_minutes("claude")),
            (Some(60), Some(50))
        );
        assert_eq!(
            (cache_minutes("codex"), idle_minutes("codex")),
            (Some(45), Some(25))
        );
        const { assert!(FLOOR < LARGE && LARGE < TRIGGER) };
    }

    #[test]
    fn windows_are_learned_per_model() {
        learn("claude", Some("test-window-model"), 1_000_000);
        assert_eq!(window("claude", Some("test-window-model")), Some(1_000_000));
        assert_eq!(window("codex", Some("test-window-model")), None);
    }
}
