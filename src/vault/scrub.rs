//! Exact-match redaction of vault values in agent-produced text.
//!
//! One process-wide needle set holds every current value and each previous
//! value still inside its grace window. It is rebuilt after every committed
//! vault change and every 15 seconds (so a lapsed grace window stops matching).
//! Only exact occurrences are found: base64, reversed, split or partial values
//! pass. Values under eight bytes are never scrubbed (too many false hits).
use super::{State, memory::Pages};
use std::{
    borrow::Cow,
    ops::Range,
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

pub(crate) const REDACTED: &str = "[redacted secret]";
/// Shown when a candidate (diff or kept file) contains a vault value.
pub(crate) const BLOCKED: &str = "A vault value appears in the candidate. Rotate it.";
const MIN: usize = 8;

/// Which vault entry a needle came from, and whether it is a value already
/// rotated out (still matched during its grace window).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tag {
    pub entry: uuid::Uuid,
    pub previous: bool,
}

/// A set of secret strings in locked pages of their own, wiped when dropped.
/// Each may name its entry.
#[derive(Default)]
pub(crate) struct Needles {
    text: Option<Pages>,
    parts: Vec<(Range<usize>, Option<Tag>)>,
    /// A locked vault holds values this set does not know.
    unknown: bool,
}

impl Needles {
    #[cfg(test)]
    pub(crate) fn new<S: AsRef<str>>(values: impl IntoIterator<Item = S>) -> Self {
        Self::tagged(values.into_iter().map(|v| (v, None)))
    }

    /// Like `new`, remembering which entry each value belongs to. A value
    /// stored twice keeps its first tag.
    pub(crate) fn tagged<S: AsRef<str>>(
        values: impl IntoIterator<Item = (S, Option<Tag>)>,
    ) -> Self {
        let values: Vec<(S, Option<Tag>)> = values.into_iter().collect();
        let mut list: Vec<(&str, Option<Tag>)> = Vec::new();
        for (value, tag) in &values {
            let value = value.as_ref();
            // A value stored with padding is also redacted without it.
            for form in [value, value.trim()] {
                if form.len() >= MIN && !list.iter().any(|(n, _)| *n == form) {
                    list.push((form, *tag));
                }
            }
        }
        if list.is_empty() {
            return Self::default();
        }
        let size = list.iter().map(|(n, _)| n.len()).sum();
        let mut text = Pages::locked(size).expect("memory for the redaction list");
        let (mut parts, mut at) = (Vec::with_capacity(list.len()), 0);
        for (needle, tag) in list {
            let part = at..at + needle.len();
            text.bytes_mut()[part.clone()].copy_from_slice(needle.as_bytes());
            at = part.end;
            parts.push((part, tag));
        }
        Self {
            text: Some(text),
            parts,
            unknown: false,
        }
    }

    fn all(&self) -> impl Iterator<Item = (&str, Option<Tag>)> {
        let text = self.text.as_ref().map_or(&[][..], Pages::bytes);
        self.parts.iter().map(|(part, tag)| {
            let needle = std::str::from_utf8(&text[part.clone()]).expect("copied as text");
            (needle, *tag)
        })
    }

    /// Text compared with this set has to be compared again once the vault
    /// is open.
    pub(crate) fn unknown(&self) -> bool {
        self.unknown
    }

    fn tagged_ranges(&self, text: &str) -> Vec<(usize, usize, Option<Tag>)> {
        let mut found = Vec::new();
        for (needle, tag) in self.all() {
            let mut at = 0;
            while let Some(i) = text[at..].find(needle) {
                let start = at + i;
                found.push((start, start + needle.len(), tag));
                // Overlapping occurrences of one value must not leave a tail.
                at = start + text[start..].chars().next().map_or(1, char::len_utf8);
            }
        }
        found.sort_unstable_by_key(|&(start, stop, _)| (start, stop));
        found
    }

    fn ranges(&self, text: &str) -> Vec<(usize, usize)> {
        self.tagged_ranges(text)
            .into_iter()
            .map(|(start, stop, _)| (start, stop))
            .collect()
    }

    /// Every exact occurrence with the entry it belongs to, sorted by start.
    /// Byte ranges only: the caller decides what, if anything, to keep.
    pub(crate) fn hits(&self, text: &str) -> Vec<(std::ops::Range<usize>, Option<Tag>)> {
        if self.parts.is_empty() || text.len() < MIN {
            return Vec::new();
        }
        self.tagged_ranges(text)
            .into_iter()
            .map(|(start, stop, tag)| (start..stop, tag))
            .collect()
    }

    /// The longest value, for text that comes in pieces.
    pub(crate) fn longest(&self) -> usize {
        self.parts.iter().map(|(n, _)| n.len()).max().unwrap_or(0)
    }

    /// Whether `test` holds for any value. It must not keep one.
    pub(crate) fn any(&self, mut test: impl FnMut(&str) -> bool) -> bool {
        self.all().any(|(n, _)| test(n))
    }

    pub(crate) fn contains(&self, text: &str) -> bool {
        self.all().any(|(n, _)| text.contains(n))
    }

    pub(crate) fn scrub<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.parts.is_empty() || text.len() < MIN {
            return Cow::Borrowed(text);
        }
        let found = self.ranges(text);
        if found.is_empty() {
            return Cow::Borrowed(text);
        }
        // Overlapping or touching matches (a needle that is a prefix of
        // another, or two values sharing bytes) become one redaction.
        let mut out = String::with_capacity(text.len());
        let mut done = 0;
        let mut emit = |out: &mut String, (start, stop): (usize, usize)| {
            out.push_str(&text[done..start]);
            out.push_str(REDACTED);
            done = stop;
        };
        let mut run: Option<(usize, usize)> = None;
        for (start, stop) in found {
            run = match run {
                Some((first, last)) if start <= last => Some((first, last.max(stop))),
                Some(closed) => {
                    emit(&mut out, closed);
                    Some((start, stop))
                }
                None => Some((start, stop)),
            };
        }
        if let Some(last) = run {
            emit(&mut out, last);
        }
        out.push_str(&text[done..]);
        Cow::Owned(out)
    }
}

struct Shared {
    needles: RwLock<Arc<Needles>>,
    /// Bumped synchronously by every change; `built` catches up asynchronously.
    wanted: AtomicU64,
    built: AtomicU64,
    gate: tokio::sync::Mutex<()>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get_or_init(|| Shared {
        // Until the first rebuild nothing is known of the vault.
        needles: RwLock::new(Arc::new(Needles {
            unknown: true,
            ..Needles::default()
        })),
        wanted: AtomicU64::new(0),
        built: AtomicU64::new(0),
        gate: tokio::sync::Mutex::new(()),
    })
}

pub(crate) fn current() -> Arc<Needles> {
    shared().needles.read().expect("scrub needles").clone()
}

fn replace(next: Needles) {
    *shared().needles.write().expect("scrub needles") = Arc::new(next);
}

/// Replace every exact occurrence of a vault value with `[redacted secret]`.
/// Borrows the input when nothing matches or no value is stored.
pub(crate) fn scrub(text: &str) -> Cow<'_, str> {
    current().scrub(text)
}

/// Like `scrub`, reusing the allocation when nothing matches.
pub(crate) fn scrub_owned(text: String) -> String {
    match current().scrub(&text) {
        Cow::Borrowed(_) => text,
        Cow::Owned(clean) => clean,
    }
}

pub(crate) fn contains_secret(text: &str) -> bool {
    current().contains(text)
}

/// Load the needles, rebuild after every vault change and as grace windows
/// lapse. Called once from `main` after `vault::init`.
pub(crate) async fn install(vault: &super::Vault) {
    vault.on_change(|| {
        // Mark first, synchronously: `settle` sees the change even before the
        // spawned rebuild has run.
        shared().wanted.fetch_add(1, Ordering::SeqCst);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(rebuild());
        }
    });
    shared().wanted.fetch_add(1, Ordering::SeqCst);
    rebuild().await;
    tokio::spawn(async {
        let mut tick = tokio::time::interval(Duration::from_secs(15));
        tick.tick().await;
        loop {
            tick.tick().await;
            shared().wanted.fetch_add(1, Ordering::SeqCst);
            rebuild().await;
        }
    });
}

/// The current values, only when the set is complete: the vault is open (or
/// was never set up) and the last rebuild succeeded. For the GitHub boundary,
/// which must not take a locked vault for an empty one. The error is one line
/// for the person.
pub(crate) async fn complete() -> Result<Arc<Needles>, String> {
    let Some(vault) = super::get() else {
        return Err("The vault isn't ready.".into());
    };
    settle().await;
    let state = shared();
    if let Some(lock) = vault.lock().await {
        return Err(lock.message().to_owned());
    }
    // Read after the lock check: a rebuild that failed or was overtaken by a
    // change leaves `built` behind.
    if state.built.load(Ordering::SeqCst) < state.wanted.load(Ordering::SeqCst) {
        settle().await;
        if state.built.load(Ordering::SeqCst) < state.wanted.load(Ordering::SeqCst) {
            return Err("The vault couldn't be read.".into());
        }
    }
    require_known(current())
}

fn require_known(needles: Arc<Needles>) -> Result<Arc<Needles>, String> {
    // The key can be ready just before unlock asks for the first rebuild.
    if needles.unknown() {
        return Err("The vault couldn't be read.".into());
    }
    Ok(needles)
}

/// Wait for a rebuild that a committed change has already requested. Runs call
/// this before starting, so a value stored (or rotated) through the API before
/// a run starts is always in the set. A change committed while a run is in
/// flight is covered within one rebuild: a single small query.
pub(crate) async fn settle() {
    let state = shared();
    if state.built.load(Ordering::SeqCst) < state.wanted.load(Ordering::SeqCst) {
        rebuild().await;
    }
}

async fn rebuild() {
    let state = shared();
    let _turn = state.gate.lock().await;
    let target = state.wanted.load(Ordering::SeqCst);
    if state.built.load(Ordering::SeqCst) >= target {
        return;
    }
    let Some(vault) = super::get() else {
        return;
    };
    let values = match vault.state().await {
        State::Empty => Ok(Vec::new()),
        State::Ready | State::Locked => vault.scrub_values().await,
    };
    match values {
        Ok(values) => {
            replace(Needles::tagged(values.iter().map(|t| {
                let tag = Tag {
                    entry: t.entry,
                    previous: t.previous,
                };
                (t.value.expose(), Some(tag))
            })));
            state.built.store(target, Ordering::SeqCst);
        }
        // Keep the previous set (never fewer needles on a transient failure);
        // `built` stays behind so the next tick or `settle` retries.
        Err(super::Error::Locked(_) | super::Error::NoValue) => {
            replace(Needles {
                unknown: true,
                ..Needles::default()
            });
            state.built.store(target, Ordering::SeqCst);
        }
        Err(_) => eprintln!("Vault redaction list could not be refreshed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "sk-test-aaaa1111bbbb";
    const B: &str = "sk-test-aaaa1111bbbbcccc";

    #[test]
    fn replaces_every_occurrence_and_borrows_otherwise() {
        let n = Needles::new([A]);
        assert_eq!(
            n.scrub(&format!("x {A} y {A}")),
            "x [redacted secret] y [redacted secret]"
        );
        assert!(matches!(n.scrub("nothing here at all"), Cow::Borrowed(_)));
        assert!(n.contains(&format!("k={A}\n")) && !n.contains("sk-test"));
    }

    #[test]
    fn empty_set_and_short_values_cost_nothing() {
        let none = Needles::new(Vec::<String>::new());
        assert!(matches!(none.scrub("anything goes"), Cow::Borrowed(_)));
        let short = Needles::new(["1234567", "  abc  "]);
        assert!(short.parts.is_empty());
        assert!(matches!(short.scrub("1234567 abc"), Cow::Borrowed(_)));
        assert!(!short.contains("1234567"));
        // Padding does not count toward the minimum, but the bare value is kept.
        assert_eq!(Needles::new(["  12345678  "]).parts.len(), 2);
    }

    #[test]
    fn a_list_from_the_closed_vault_is_incomplete_until_rebuilt() {
        let empty = Arc::new(Needles::default());
        assert!(require_known(empty).is_ok());
        let unknown = Arc::new(Needles {
            unknown: true,
            ..Needles::default()
        });
        assert_eq!(
            require_known(unknown).err().as_deref(),
            Some("The vault couldn't be read.")
        );
    }

    #[test]
    fn a_prefix_needle_and_its_longer_sibling_become_one_redaction() {
        for set in [[A, B], [B, A]] {
            let n = Needles::new(set);
            assert_eq!(n.scrub(&format!("[{B}]")), "[[redacted secret]]");
            assert_eq!(n.scrub(&format!("[{A}]")), "[[redacted secret]]");
        }
    }

    #[test]
    fn overlapping_values_and_self_overlap_leave_no_tail() {
        let n = Needles::new(["abcdefgh", "efghijkl"]);
        assert_eq!(n.scrub("<abcdefghijkl>"), "<[redacted secret]>");
        // The same value overlapping itself is one run, not a match plus a tail.
        let n = Needles::new(["aaaaaaaa"]);
        assert_eq!(n.scrub("aaaaaaaaaaaa!"), "[redacted secret]!");
        // Touching matches merge.
        let n = Needles::new(["abcdefgh"]);
        assert_eq!(n.scrub("abcdefghabcdefgh"), "[redacted secret]");
    }

    #[test]
    fn multibyte_text_around_and_inside_values_stays_valid() {
        let n = Needles::new(["tökén-ключ-🔑-123"]);
        assert_eq!(n.scrub("é🔑tökén-ключ-🔑-123ü€"), "é🔑[redacted secret]ü€");
        assert_eq!(n.scrub("é🔑tökén-ключ-🔑-12"), "é🔑tökén-ключ-🔑-12");
        let n = Needles::new(["€€€€€€€€"]);
        assert_eq!(n.scrub("€€€€€€€€€"), "[redacted secret]");
    }

    #[test]
    fn rebuilding_replaces_old_needles() {
        replace(Needles::new([A]));
        assert_eq!(scrub(A), REDACTED);
        assert!(contains_secret(&format!("<{A}>")));
        assert_eq!(scrub_owned(format!("a{A}")), "a[redacted secret]");
        replace(Needles::new([B]));
        // The previous value is gone once the set is rebuilt without it.
        assert!(matches!(scrub(A), Cow::Borrowed(_)));
        assert_eq!(scrub(B), REDACTED);
        replace(Needles::default());
        assert!(!contains_secret(B));
    }
}
