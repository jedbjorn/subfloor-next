//! Secret detection for text that reaches an agent's context: exact vault
//! values (which entry matched) and known token shapes (AWS, GitHub, `sk-`
//! keys, Slack, Google, JSON web tokens, private keys, `password=` values).
//!
//! `detect` is pure: text in, findings out (kind or vault entry, a short
//! fingerprint, byte range). It never returns, stores or prints a value.
//! `seen` is the one call a scan point makes: it copies the text onto a
//! bounded queue and returns at once. A full queue never waits: the text is
//! skipped and its turn noted as partly unscanned. A finding never blocks,
//! pauses, stops or changes a turn or its output. No model is involved and
//! no text leaves the machine.
use super::scrub::{self, Needles, Tag};
use crate::made_up;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::Path,
    sync::{
        LazyLock, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::mpsc;
use uuid::Uuid;

/// What matched. A token shape is a fixed label, never the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// A value stored in the vault. `previous` is a value already rotated out.
    Vault {
        entry: Uuid,
        previous: bool,
    },
    Shape(&'static str),
}

/// One finding in one text. Debug shows the kind, fingerprint and range only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub kind: Kind,
    /// First 12 hex characters of sha256 over this install's salt and the value.
    pub fingerprint: String,
    pub range: Range<usize>,
}

// ---------------------------------------------------------------------------
// Token shapes. The issuer formats are in `issuers`, the one list.

mod issuers;
mod passage;
pub(crate) use issuers::form;
#[cfg(test)]
pub(crate) use issuers::tests::samples;
pub(crate) use passage::Passage;

pub(crate) const PRIVATE_KEY: &str = "private key";
pub(crate) const ASSIGNMENT: &str = "password or token assignment";
/// Names whose value may be one.
const KEYS: [&str; 7] = [
    "password",
    "passwd",
    "secret",
    "api_key",
    "apikey",
    "token",
    "access_key",
];

/// Byte offset of a subslice of `text`.
fn offset(text: &str, part: &str) -> usize {
    part.as_ptr() as usize - text.as_ptr() as usize
}

/// Private key blocks: from `-----BEGIN ` through the matching END line,
/// or to the end of the text when it was cut.
fn private_keys(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(i) = text[at..].find("-----BEGIN ") {
        let start = at + i;
        let line_end = text[start..].find('\n').map_or(text.len(), |n| start + n);
        let Some(head) = text[start..line_end].find("PRIVATE KEY-----") else {
            at = start + 11;
            continue;
        };
        // The line breaks can be escaped, with the whole key on one line.
        let body = start + head + "PRIVATE KEY-----".len();
        let stop = text[body..]
            .find("-----END ")
            .and_then(|e| {
                let from = body + e;
                text[from..]
                    .find("PRIVATE KEY-----")
                    .map(|k| from + k + "PRIVATE KEY-----".len())
            })
            .unwrap_or(text.len());
        found.push(start..stop);
        at = stop.max(start + 11);
    }
    found
}

/// Every token-shaped value with its byte range, in text order per rule:
/// private keys, then single tokens, then `password=`-style values. One that
/// is made up as a whole (`crate::made_up`) is none.
pub(crate) fn shapes(text: &str) -> Vec<(&'static str, Range<usize>)> {
    let mut found: Vec<(&'static str, Range<usize>)> = private_keys(text)
        .into_iter()
        .filter(|r| !made_up::key_block(&text[r.clone()]))
        .map(|r| (PRIVATE_KEY, r))
        .collect();
    found.extend(token_shapes(text));
    found
}

fn token_shapes(text: &str) -> Vec<(&'static str, Range<usize>)> {
    let mut found = Vec::new();
    let separators = |c: char| c.is_whitespace() || "\"'`,;()[]{}<>|=:".contains(c);
    found.extend(
        issuers::words(text, separators)
            .into_iter()
            .filter(|(_, range)| !placeholder(&text[range.clone()])),
    );
    let lower = text.to_ascii_lowercase();
    for key in KEYS {
        let mut at = 0;
        while let Some(i) = lower[at..].find(key) {
            let after = &text[at + i + key.len()..];
            at += i + key.len();
            let after = after.trim_start_matches(['"', '\'', ' ']);
            let Some(value) = after.strip_prefix(['=', ':']) else {
                continue;
            };
            let value = value
                .trim_start_matches([' ', '"', '\''])
                .split(|c: char| c.is_whitespace() || "\"'`,;".contains(c))
                .next()
                .unwrap_or_default();
            if value.len() >= 12
                && value.bytes().any(|b| b.is_ascii_digit())
                && value.bytes().any(|b| b.is_ascii_alphabetic())
                && !value.starts_with(['<', '$', '{', '*'])
                && !placeholder(value)
            {
                let start = offset(text, value);
                found.push((ASSIGNMENT, start..start + value.len()));
            }
        }
    }
    found
}

/// The same for a value cut out of code: what closes it there is not a part.
fn placeholder(value: &str) -> bool {
    let value = ["\\n", "\\r"]
        .iter()
        .fold(value, |v, end| v.trim_end_matches(end));
    issuers::made_up(value.trim_end_matches([')', ']', '}', '>', '\\', '.', '!', '?']))
}

// ---------------------------------------------------------------------------
// Fingerprints.

static SALT: OnceLock<[u8; 32]> = OnceLock::new();
const SALT_FILE: &str = "exposure.salt";

fn random_salt() -> [u8; 32] {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut salt = [0u8; 32];
    if SystemRandom::new().fill(&mut salt).is_err() {
        // Never a fixed salt: fall back to process-unique material.
        let seed = format!("{:?}{}", std::time::SystemTime::now(), std::process::id());
        salt.copy_from_slice(&Sha256::digest(seed.as_bytes()));
    }
    salt
}

/// Read this install's salt from the state directory, creating it (mode
/// 0600) on first start. Kept outside the database, like the vault key, so a
/// dump alone cannot confirm a guessed value against a fingerprint.
pub(crate) fn install(state: &Path) {
    let path = state.join(SALT_FILE);
    let salt = match load_salt(&path) {
        Some(salt) => salt,
        None => {
            let salt = random_salt();
            if let Err(e) = write_salt(&path, &salt) {
                eprintln!(
                    "Exposure fingerprints stay valid only until restart: {}",
                    e.kind()
                );
            }
            salt
        }
    };
    let _ = SALT.set(salt);
}

fn load_salt(path: &Path) -> Option<[u8; 32]> {
    std::fs::read(path).ok()?.try_into().ok()
}

fn write_salt(path: &Path, salt: &[u8; 32]) -> std::io::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(salt)?;
    file.sync_all()
}

fn salt() -> &'static [u8; 32] {
    SALT.get_or_init(random_salt)
}

/// First 12 hex characters of sha256(salt, value).
pub(crate) fn fingerprint_with(salt: &[u8], value: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(salt);
    hash.update([0]);
    hash.update(value.as_bytes());
    hash.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---------------------------------------------------------------------------
// Detection.

/// Findings in `text` against the current vault values and the token shapes.
pub(crate) fn detect(text: &str) -> Vec<Hit> {
    detect_with(&scrub::current(), salt(), text)
}

/// `detect` with explicit needles and salt. A vault match wins over any
/// token shape it overlaps; overlapping matches of one entry are one hit.
pub(crate) fn detect_with(needles: &Needles, salt: &[u8], text: &str) -> Vec<Hit> {
    let mut hits = vault_hits(needles, salt, text);
    let vault = hits.len();
    for (shape, range) in shapes(text) {
        let overlaps = |h: &Hit| h.range.start < range.end && range.start < h.range.end;
        if hits[..vault].iter().any(overlaps) {
            continue;
        }
        hits.push(Hit {
            kind: Kind::Shape(shape),
            fingerprint: fingerprint_with(salt, text[range.clone()].trim()),
            range,
        });
    }
    hits
}

/// The vault values in `text`, and nothing else.
fn vault_hits(needles: &Needles, salt: &[u8], text: &str) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    for (range, tag) in needles.hits(text) {
        let Some(Tag { entry, previous }) = tag else {
            continue;
        };
        let kind = Kind::Vault { entry, previous };
        if let Some(last) = hits
            .last_mut()
            .filter(|h| h.kind == kind && range.start <= h.range.end)
        {
            last.range.end = last.range.end.max(range.end);
            continue;
        }
        hits.push(Hit {
            kind,
            fingerprint: String::new(),
            range,
        });
    }
    for hit in &mut hits {
        // A padded value and its trimmed form are the same secret.
        hit.fingerprint = fingerprint_with(salt, text[hit.range.clone()].trim());
    }
    hits
}

/// What must not go to GitHub: every vault value, and every real key by its
/// issuer's exact format (`issuers`). `path` is the file `text` comes from,
/// or empty. A `password=` style value counts only when the vault holds it.
pub(crate) fn boundary(needles: &Needles, text: &str, path: &str) -> Vec<(Kind, Range<usize>)> {
    let mut found: Vec<(Kind, Range<usize>)> = needles
        .hits(text)
        .into_iter()
        .filter_map(|(range, tag)| {
            let Tag { entry, previous } = tag?;
            Some((Kind::Vault { entry, previous }, range))
        })
        .collect();
    let vault = found.len();
    for (shape, range) in issuers::real(text, path) {
        let overlaps = |(_, r): &(Kind, Range<usize>)| r.start < range.end && range.start < r.end;
        if !found[..vault].iter().any(overlaps) {
            found.push((Kind::Shape(shape), range));
        }
    }
    found.sort_by_key(|(_, r)| r.start);
    found
}

/// `boundary` with the fingerprints of `detect`, for a notice.
fn real(needles: &Needles, salt: &[u8], text: &str, path: &str) -> Vec<Hit> {
    boundary(needles, text, path)
        .into_iter()
        .map(|(kind, range)| Hit {
            kind,
            fingerprint: fingerprint_with(salt, text[range.clone()].trim()),
            range,
        })
        .collect()
}

/// The keyed digest of a value allowed on GitHub, for one repository. Keyed
/// with this install's salt, which is kept outside the database.
pub(crate) fn allow_digest(repository: &str, value: &str) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<Sha256>::new_from_slice(salt()).expect("any key length");
    mac.update(b"github\0");
    mac.update(repository.to_ascii_lowercase().as_bytes());
    mac.update(b"\0");
    mac.update(value.trim().as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `text` with every finding and everything that begins like a key replaced
/// by `…`, whitespace folded, at most `max` characters: safe to keep as
/// "where it appeared".
pub(crate) fn clean(text: &str, max: usize) -> String {
    let mut ranges: Vec<Range<usize>> = detect(text).into_iter().map(|h| h.range).collect();
    ranges.extend(issuers::like(text));
    ranges.sort_by_key(|r| r.start);
    let mut out = String::with_capacity(text.len().min(max * 4));
    let mut done = 0;
    for r in ranges {
        if r.start >= done {
            out.push_str(&text[done..r.start]);
            out.push('…');
        }
        done = done.max(r.end);
    }
    out.push_str(&text[done.min(text.len())..]);
    // A redaction marker the scrubber already wrote stays as it is.
    let folded = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = folded.chars().take(max).collect();
    if short.len() < folded.len() {
        short.pop();
        short.push('…');
    }
    short
}

// ---------------------------------------------------------------------------
// Scan points.

/// How the text reached the agent's context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Direction {
    /// Read from a file (`runner::taps`).
    File,
    /// Output of a command or check.
    Command,
    /// Sent by the person in a chat.
    Person,
    /// Written by the model.
    Model,
    /// Written by the host (a server reply to a tool, a log it relays).
    Host,
}

/// Which chat, run and project a scan belongs to. Missing parts are filled
/// from the run (or chat) when the finding is recorded; nothing known at all
/// is a server-wide finding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Scope {
    pub project: Option<Uuid>,
    pub chat: Option<Uuid>,
    pub run: Option<Uuid>,
}

impl Scope {
    pub(crate) fn run(run: Uuid) -> Self {
        Self {
            run: Some(run),
            ..Self::default()
        }
    }

    /// Explicit parts win; the rest come from `other`.
    fn or(self, other: Scope) -> Self {
        Self {
            project: self.project.or(other.project),
            chat: self.chat.or(other.chat),
            run: self.run.or(other.run),
        }
    }
}

tokio::task_local! {
    static SCOPE: Scope;
}

/// Run `work` with `scope` as the default for every `seen` inside it (the
/// same task only: a spawned task passes its scope on explicitly).
pub(crate) async fn within<F: std::future::Future>(scope: Scope, work: F) -> F::Output {
    let scope = scope.or(current());
    SCOPE.scope(scope, work).await
}

/// The scope set by the nearest `within`, if any.
pub(crate) fn current() -> Scope {
    SCOPE.try_with(|s| *s).unwrap_or_default()
}

/// Where a text appeared: the surface (tool name or place), a path or the
/// first words of a command (cleaned before it is kept), and the direction.
#[derive(Clone, Debug)]
pub(crate) struct At {
    pub surface: &'static str,
    pub detail: String,
    pub direction: Direction,
    pub scope: Scope,
    /// Only vault values and real keys by their issuer's exact format.
    real: bool,
}

impl At {
    pub(crate) fn new(surface: &'static str, direction: Direction) -> Self {
        Self {
            surface,
            detail: String::new(),
            direction,
            scope: current(),
            real: false,
        }
    }

    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// Text that is mostly code or logs: count real keys only.
    pub(crate) fn real(mut self) -> Self {
        self.real = true;
        self
    }

    /// Explicit scope parts; the rest stay from the surrounding `within`.
    pub(crate) fn scope(mut self, scope: Scope) -> Self {
        self.scope = scope.or(self.scope);
        self
    }
}

struct Item {
    at: At,
    text: String,
}

/// Items waiting at most; a scan point never waits for room.
const DEPTH: usize = 512;
/// Bytes waiting at most across all items.
const BYTES: usize = 64 << 20;

static QUEUE: OnceLock<mpsc::Sender<Item>> = OnceLock::new();
static QUEUED: AtomicUsize = AtomicUsize::new(0);
/// Texts skipped because the queue was full, by scope, until the worker
/// records them.
static GAPS: Mutex<Vec<(Scope, u32)>> = Mutex::new(Vec::new());

fn gap(scope: Scope) {
    let mut gaps = GAPS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, n)) = gaps.iter_mut().find(|(s, _)| *s == scope) {
        *n = n.saturating_add(1);
    } else if gaps.len() < 1024 {
        gaps.push((scope, 1));
    }
}

/// What was scanned while the vault was locked: its values were not known,
/// so it is compared with them once the vault is open.
#[derive(Default)]
struct Later {
    items: Vec<Item>,
    bytes: usize,
    /// The note on each turn that not all of its text was compared yet.
    notes: HashMap<Scope, i64>,
}

static LATER: Mutex<Option<Later>> = Mutex::new(None);

fn later() -> MutexGuard<'static, Option<Later>> {
    LATER.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Later {
    /// Keep the item, as long as there is room. Without it the turn stays
    /// noted as partly unscanned, as it does when the server ends first.
    async fn keep(app: &crate::App, item: Item) {
        let (scope, size) = (item.at.scope, item.text.len());
        let known = {
            let mut later = later();
            let later = later.get_or_insert_default();
            if later.bytes + size > BYTES {
                None
            } else {
                later.bytes += size;
                later.items.push(item);
                Some(later.notes.contains_key(&scope))
            }
        };
        match known {
            None => gap(scope),
            Some(true) => {}
            Some(false) => {
                if let Some(note) = note(app, scope, 1).await
                    && let Some(later) = &mut *later()
                {
                    later.notes.insert(scope, note);
                }
            }
        }
    }

    /// Compare what was kept with the values that are known by now.
    async fn compare(app: &crate::App) {
        let Some(Later { items, notes, .. }) = later().take() else {
            return;
        };
        let mut failed = HashSet::new();
        let mut told = HashSet::new();
        for Item { at, text } in items {
            let hits = vault_hits(&scrub::current(), salt(), &text);
            if !hits.is_empty() && !report(app, &at, &text, hits, Some(&mut told)).await {
                failed.insert(at.scope);
            }
        }
        let done: Vec<i64> = notes
            .into_iter()
            .filter(|(scope, _)| !failed.contains(scope))
            .map(|(_, note)| note)
            .collect();
        if let Err(e) = crate::exposure::compared(app, &done).await {
            eprintln!(
                "Could not clear the unscanned turns: {}",
                crate::exposure::short(&e)
            );
        }
    }
}

/// The values are gone for good: nothing will be compared with them, and the
/// notes on the turns stay.
pub(crate) fn never_compared() {
    later().take();
}

async fn note_gaps(app: &crate::App) {
    let gaps = std::mem::take(&mut *GAPS.lock().unwrap_or_else(PoisonError::into_inner));
    for (scope, skipped) in gaps {
        note(app, scope, skipped).await;
    }
}

async fn note(app: &crate::App, scope: Scope, skipped: u32) -> Option<i64> {
    crate::exposure::unscanned(app, scope, skipped)
        .await
        .inspect_err(|e| {
            eprintln!(
                "Could not note an unscanned turn: {}",
                crate::exposure::short(e)
            );
        })
        .ok()
}

/// Hand `text` to the exposure scanner and return at once. Never blocks,
/// never changes `text` and never fails the caller. Before `start` (unit
/// tests, the CLI) it does nothing.
pub(crate) fn seen(at: At, text: &str) {
    if text.len() < 8 {
        return;
    }
    let Some(queue) = QUEUE.get() else {
        return;
    };
    if QUEUED.fetch_add(text.len(), Ordering::SeqCst) + text.len() > BYTES {
        QUEUED.fetch_sub(text.len(), Ordering::SeqCst);
        gap(at.scope);
        return;
    }
    let item = Item {
        at,
        text: text.to_owned(),
    };
    if let Err(e) = queue.try_send(item) {
        let item = match e {
            mpsc::error::TrySendError::Full(item) | mpsc::error::TrySendError::Closed(item) => item,
        };
        QUEUED.fetch_sub(item.text.len(), Ordering::SeqCst);
        gap(item.at.scope);
    }
}

/// `seen`, then the scrubber's usual redaction, for a scrub site that
/// relays text: what is removed is exactly what `scrub_owned` removes.
pub(crate) fn scrub_owned(at: At, text: String) -> String {
    seen(at, &text);
    scrub::scrub_owned(text)
}

/// The ranges a box must hide before returning text to an agent.
pub(crate) fn box_ranges(text: &str, extra: &Needles) -> Vec<Range<usize>> {
    box_ranges_with(text, &scrub::current(), Some(extra), true)
}

fn box_ranges_with(
    text: &str, needles: &Needles, extra: Option<&Needles>, private: bool,
) -> Vec<Range<usize>> {
    let shaped = if private { shapes(text) } else { token_shapes(text) };
    let mut ranges: Vec<_> = needles
        .hits(text)
        .into_iter()
        .chain(extra.into_iter().flat_map(|extra| extra.hits(text)))
        .map(|(range, _)| range)
        .chain(shaped.into_iter().map(|(_, range)| range))
        .chain(issuers::real(text, "").into_iter()
            .filter(|(kind, _)| private || *kind != PRIVATE_KEY)
            .map(|(_, range)| range))
        .collect();
    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if let Some(last) = merged.last_mut().filter(|last| range.start <= last.end) {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

pub(crate) fn box_output(text: &str) -> String {
    let mut out = String::new();
    let mut at = 0;
    for range in box_ranges(text, &Needles::default()) {
        out.push_str(&text[at..range.start]);
        out.push_str(scrub::REDACTED);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Scrub a patch without losing line breaks or bytes Git reports as text.
pub(crate) fn box_patch(bytes: &[u8]) -> Vec<u8> {
    let keys = without_key_blocks(bytes);
    let needles = scrub::current();
    let mut result = Vec::with_capacity(keys.len());
    for line in keys.split_inclusive(|byte| *byte == b'\n') {
        let body = line.strip_suffix(b"\n").map(|line| line.strip_suffix(b"\r").unwrap_or(line))
            .unwrap_or(line);
        scrub_fragments(body, &needles, &mut result);
        result.extend(&line[body.len()..]);
    }
    result
}

/// Scrub text in a file without dropping bytes that are not UTF-8.
pub(crate) fn box_bytes(bytes: &[u8]) -> Vec<u8> {
    let keys = without_key_blocks(bytes);
    let needles = scrub::current();
    let mut result = Vec::with_capacity(keys.len());
    scrub_fragments(&keys, &needles, &mut result);
    result
}

fn scrub_fragments(bytes: &[u8], needles: &Needles, result: &mut Vec<u8>) {
    for chunk in bytes.utf8_chunks() {
        let text = chunk.valid();
        // A compiled file can have millions of fragments too short for a
        // key format. Exact vault values can still be this short.
        let short = (text.len() < 16).then(|| needles.scrub(text));
        if let Some(clean) = short && (matches!(clean, std::borrow::Cow::Borrowed(_)) || !text.contains('\n')) {
            result.extend_from_slice(clean.as_bytes());
        } else {
            let mut at = 0;
            for range in box_ranges_with(text, needles, None, false) {
                result.extend(&text.as_bytes()[at..range.start]);
                result.extend(scrub::REDACTED.bytes());
                let part = &text.as_bytes()[range.clone()];
                for newline in memchr::memchr_iter(b'\n', part) {
                    if newline != 0 && part[newline - 1] == b'\r' {
                        result.push(b'\r');
                    }
                    result.push(b'\n');
                }
                at = range.end;
            }
            result.extend(&text.as_bytes()[at..]);
        }
        result.extend(chunk.invalid());
    }
}

/// Look for complete PEM blocks before splitting on newlines or bad bytes.
/// The detection copy uses one space per bad byte, so ranges still index the
/// original file. Only a file with a PEM opener needs this pass.
fn without_key_blocks(bytes: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    use std::borrow::Cow;
    if memchr::memmem::find(bytes, b"-----BEGIN ").is_none() {
        return Cow::Borrowed(bytes);
    }
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(std::iter::repeat_n(' ', chunk.invalid().len()));
    }
    let mut result = Vec::with_capacity(bytes.len());
    let mut at = 0;
    for (range, diff) in file_key_blocks(&text) {
        result.extend(&bytes[at..range.start]);
        result.extend(scrub::REDACTED.bytes());
        for (index, line) in bytes[range.clone()].split_inclusive(|b| *b == b'\n').enumerate() {
            if diff && index != 0 && matches!(line.first(), Some(b'+' | b'-' | b' ')) {
                result.push(line[0]);
            }
            for chunk in line.utf8_chunks() {
                result.extend(chunk.invalid());
            }
            if line.ends_with(b"\r\n") {
                result.extend(b"\r\n");
            } else if line.ends_with(b"\n") {
                result.push(b'\n');
            }
        }
        at = range.end;
    }
    result.extend(&bytes[at..]);
    Cow::Owned(result)
}

fn file_key_blocks(text: &str) -> Vec<(Range<usize>, bool)> {
    let line_marker = |at| text[..at].rsplit('\n').next().unwrap_or_default()
        .as_bytes().first().copied().filter(|b| matches!(b, b'+' | b'-' | b' '));
    let mut found: Vec<(Range<usize>, bool)> = Vec::new();
    for (start, opener) in text.match_indices("-----BEGIN ") {
        let label = start + opener.len();
        let Some((head, _)) = text[label..].split('\n').next().and_then(|s| s.split_once("-----")) else {
            continue;
        };
        if !(head.ends_with("PRIVATE KEY") || head.ends_with("PRIVATE KEY BLOCK"))
            || !head.bytes().all(|b| b.is_ascii_uppercase() || b == b' ')
        {
            continue;
        }
        let body = label + head.len() + 5;
        let end = format!("-----END {}", &text[label..body]);
        let side = line_marker(start);
        // In a diff both versions can share context lines. An END on the
        // other side cannot close a key, and context belongs to both sides.
        let (mut old, mut new) = (side == Some(b'+'), side == Some(b'-'));
        let stop = text[body..].match_indices(&end).find_map(|(at, _)| {
            let marker = line_marker(body + at);
            old |= marker != Some(b'+');
            new |= marker != Some(b'-');
            (side.is_none() || old && new).then_some(body + at + end.len())
        }).unwrap_or(text.len());
        let block = &text[start..stop];
        let plain = if side.is_some() {
            // The opening marker stands before the range.
            let mut lines = block.split('\n');
            let mut plain = lines.next().unwrap_or_default().to_owned();
            for line in lines {
                plain.push('\n');
                plain.push_str(line.strip_prefix(['+', '-', ' ']).unwrap_or(line));
            }
            std::borrow::Cow::Owned(plain)
        } else {
            std::borrow::Cow::Borrowed(block)
        };
        if made_up::key_block(&plain) {
            continue;
        }
        if let Some((range, diff)) = found.last_mut().filter(|(range, _)| range.end > start) {
            range.end = range.end.max(stop);
            *diff |= side.is_some();
        } else {
            found.push((start..stop, side.is_some()));
        }
        if stop == text.len() {
            break;
        }
    }
    found
}

/// One place a secret was seen, as stored (never the value).
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct Sighting {
    pub pattern: Option<Value>,
    pub surface: &'static str,
    pub detail: String,
    pub direction: Direction,
    /// The line it stood in, without it. None when that could not be kept safely.
    pub passage: Option<Passage>,
}

/// One sighting per run, place and secret: a value repeated inside one
/// answer, or redacted twice on its way to the database, counts once.
struct Recent {
    seen: HashSet<(Uuid, String, &'static str)>,
    order: VecDeque<(Uuid, String, &'static str)>,
}

impl Recent {
    const CAP: usize = 4096;

    fn new() -> Self {
        Self {
            seen: HashSet::new(),
            order: VecDeque::new(),
        }
    }

    /// True the first time a key is offered.
    fn first(&mut self, key: (Uuid, String, &'static str)) -> bool {
        if !self.seen.insert(key.clone()) {
            return false;
        }
        self.order.push_back(key);
        if self.order.len() > Self::CAP
            && let Some(old) = self.order.pop_front()
        {
            self.seen.remove(&old);
        }
        true
    }
}

static RECENT: LazyLock<Mutex<Recent>> = LazyLock::new(|| Mutex::new(Recent::new()));

/// The original warning must be able to return even in the same run if
/// the exception is removed or the value appears under another key.
pub(crate) fn forget(fingerprint: &str) {
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    recent.seen.retain(|(_, fp, _)| fp != fingerprint);
    recent.order.retain(|(_, fp, _)| fp != fingerprint);
}

/// The scanner: one task draining the queue into the findings store.
/// Called once from `main`, after the vault and its redaction list.
pub(crate) fn start(app: crate::App) {
    let (tx, mut rx) = mpsc::channel::<Item>(DEPTH);
    if QUEUE.set(tx).is_err() {
        return;
    }
    tokio::spawn(async move {
        loop {
            let next = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await;
            note_gaps(&app).await;
            if !scrub::current().unknown() {
                Later::compare(&app).await;
            }
            let item = match next {
                Ok(Some(item)) => item,
                Ok(None) => return,
                Err(_) => continue,
            };
            QUEUED.fetch_sub(item.text.len(), Ordering::SeqCst);
            let needles = scrub::current();
            scan(&app, &needles, &item).await;
            if needles.unknown() {
                Later::keep(&app, item).await;
            }
        }
    });
}

/// Only structural labels, never a sample, a literal separator or a
/// regular expression from the input. Don't generalize an unknown shape.
fn value_shape(mut value: &str) -> Option<String> {
    let mut parts = Vec::new();
    while !value.is_empty() {
        if parts.len() >= 64 {
            return None;
        }
        let (part, size) = match value.as_bytes()[0] {
            _ if value.get(..36).is_some_and(|s| Uuid::try_parse(s).is_ok()) => ("uuid", 36),
            b'a'..=b'z' | b'A'..=b'Z' => (
                "word",
                value.bytes().take_while(u8::is_ascii_alphabetic).count(),
            ),
            b'0'..=b'9' => (
                "digits",
                value.bytes().take_while(u8::is_ascii_digit).count(),
            ),
            b'/' => ("slash", 1),
            b'.' => ("dot", 1),
            b'_' => ("underscore", 1),
            b'-' => ("dash", 1),
            b'(' => ("open", 1),
            b')' => ("close", 1),
            b':' => ("colon", 1),
            b'+' => ("plus", 1),
            b'=' => ("equals", 1),
            b'@' => ("at", 1),
            b'!' => ("bang", 1),
            b'#' => ("hash", 1),
            b'?' => ("question", 1),
            b'&' => ("and", 1),
            b'%' => ("percent", 1),
            b'~' => ("tilde", 1),
            b'*' => ("star", 1),
            b'$' => ("dollar", 1),
            b'[' => ("left bracket", 1),
            b']' => ("right bracket", 1),
            b'{' => ("left brace", 1),
            b'}' => ("right brace", 1),
            _ => return None,
        };
        parts.push(part);
        value = &value[size..];
    }
    Some(parts.join(" "))
}

/// Keep the full identifier, not just the suffix matched by the detector:
/// a rule for "token" must not silence "access_token".
fn pattern(text: &str, hit: &Hit, covered: usize) -> Option<Value> {
    let Kind::Shape(rule) = hit.kind else {
        return None;
    };
    let before = text[..hit.range.start].trim_end_matches([' ', '"', '\'']);
    let key = match before.strip_suffix([':', '=']) {
        Some(left) => left
            .trim_end_matches([' ', '"', '\''])
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !"_-.".contains(c))
            .next()?
            .trim_start_matches('-'),
        None => "",
    };
    // A nested assignment can make part of another match look like a key.
    if (!key.is_empty() && offset(text, key) < covered)
        || key.len() > 80
        || scrub::contains_secret(key)
        || !issuers::like(key).is_empty()
        || (rule == ASSIGNMENT && key.is_empty())
    {
        return None;
    }
    let mut pattern = json!({"rule": rule, "key": key});
    if let Some(shape) = value_shape(&text[hit.range.clone()]) {
        pattern["shape"] = json!(shape);
    }
    Some(pattern)
}

async fn scan(app: &crate::App, needles: &Needles, Item { at, text }: &Item) {
    let hits = if at.real {
        let path = matches!(at.direction, Direction::File).then_some(at.detail.as_str());
        real(needles, salt(), text, path.unwrap_or_default())
    } else {
        detect_with(needles, salt(), text)
    };
    if !hits.is_empty() {
        report(app, at, text, hits, None).await;
    }
}

/// Record the hits in one text, each once per run and place, also over the
/// texts that share `told`. False when one could not be recorded.
async fn report(
    app: &crate::App,
    at: &At,
    text: &str,
    mut hits: Vec<Hit>,
    mut told: Option<&mut HashSet<(Scope, String, &'static str)>>,
) -> bool {
    // A word with its own issuer rule wins over an assignment at the same range.
    hits.sort_by_key(|h| (h.range.start, h.range.end));
    hits.dedup_by(|a, b| a.range == b.range);
    let mut covered = 0;
    let hits: Vec<_> = hits
        .into_iter()
        .map(|hit| {
            let pattern = pattern(text, &hit, covered);
            covered = covered.max(hit.range.end);
            (pattern, hit)
        })
        .collect();
    let detail = if hits
        .iter()
        .any(|(_, hit)| at.detail.contains(&text[hit.range.clone()]))
    {
        "…".into()
    } else {
        clean(&at.detail, 80)
    };
    let mut sighting = Sighting {
        pattern: None,
        surface: at.surface,
        detail,
        direction: at.direction,
        passage: None,
    };
    // Log every exception before repeated warnings collapse. A logging
    // failure must leave the warnings visible.
    let patterns: Vec<_> = hits
        .iter()
        .enumerate()
        .filter_map(|(i, (pattern, hit))| match hit.kind {
            Kind::Vault { .. } => None,
            Kind::Shape(rule) => Some(json!({
                "idx": i, "pattern": pattern, "rule": rule, "fp": hit.fingerprint
            })),
        })
        .collect();
    let quiet = crate::exposure::log_matches(app, at.scope, &sighting, &patterns)
        .await
        .unwrap_or_else(|e| {
            eprintln!(
                "Could not record exposure exceptions: {}",
                crate::exposure::short(&e)
            );
            HashSet::new()
        });
    let mut once = HashMap::new();
    for (i, (pattern, hit)) in hits.into_iter().enumerate() {
        if quiet.contains(&(i as i64)) {
            continue;
        }
        once.entry(hit.fingerprint)
            .or_insert((hit.kind, pattern, hit.range));
    }
    let (mut secrets, mut all) = (None, true);
    for (fingerprint, (kind, pattern, range)) in once {
        sighting.pattern = pattern;
        let first = match (&mut told, at.scope.run) {
            (Some(told), _) => told.insert((at.scope, fingerprint.clone(), at.surface)),
            (None, Some(run)) => RECENT
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .first((run, fingerprint.clone(), at.surface)),
            (None, None) => true,
        };
        if !first {
            continue;
        }
        let secrets = secrets.get_or_insert_with(|| passage::secrets(text));
        sighting.passage = passage::around(text, &range, secrets);
        if let Err(e) = crate::exposure::record(app, at.scope, kind, &fingerprint, &sighting).await
        {
            eprintln!(
                "Could not record an exposure finding: {}",
                crate::exposure::short(&e)
            );
            all = false;
        }
    }
    all
}

#[cfg(test)]
pub(crate) async fn scan_command(app: &crate::App, run: Uuid, text: String) {
    let at = At::new("check", Direction::Command).scope(Scope::run(run));
    scan(app, &scrub::current(), &Item { at, text }).await;
}

/// What two turns said while the vault was locked, then the vault opens.
#[cfg(test)]
pub(crate) async fn locked_meanwhile(app: &crate::App, said: [(Uuid, String); 2]) {
    for (run, text) in said {
        let at = At::new("answer", Direction::Model).scope(Scope::run(run));
        Later::keep(app, Item { at, text }).await;
    }
    note_gaps(app).await;
    let marked: i64 = sqlx::query_scalar("SELECT count(DISTINCT run_id) FROM exposure_gaps")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(marked, 2);
    Later::compare(app).await;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    #[ignore = "Manual timing against the local debug build"]
    fn scrub_compiled_file() {
        use std::{io::Read, time::Instant};
        let mut bytes = Vec::new();
        std::fs::File::open("target/debug/subfloord").unwrap()
            .take(30 * 1024 * 1024).read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len(), 30 * 1024 * 1024);
        assert!(bytes.starts_with(b"\x7fELF"));
        let start = Instant::now();
        let result = std::hint::black_box(box_bytes(&bytes));
        println!("30 MiB compiled file: {:.3}s, {} bytes after scrubbing",
                 start.elapsed().as_secs_f64(), result.len());
    }

    #[test]
    fn patch_scrubs_key_bodies_and_keeps_diff_lines_and_odd_bytes() {
        let block = pem();
        for marker in ['+', '-', ' '] {
            let diff = block.replace('\n', &format!("\r\n{marker}"));
            let text = format!("example first\n{marker}{diff}\n+example last\n");
            let bytes = [b"\xff".as_slice(), text.as_bytes()].concat();
            let expected = format!("example first\n{marker}[redacted secret]\r\n{marker}\r\n{marker}\n+example last\n");
            assert_eq!(box_patch(&bytes), [b"\xff".as_slice(), expected.as_bytes()].concat());
        }
        let head = block.lines().next().unwrap();
        let end = block.lines().last().unwrap();
        let mixed = format!("+{head}\n-{head}\n+Qpw35wkeA\n+{end}\n-Xl8cQAz6A\n-{end}\n example done\n");
        let masked = box_patch(mixed.as_bytes());
        assert_eq!(masked, b"+[redacted secret]\n-\n+\n+\n-\n-\n example done\n");
        let example = format!("-{head}\n-example0123\n-{end}\n");
        assert_eq!(box_patch(example.as_bytes()), example.as_bytes());
        let pgp = format!("+{head}\n+Qpw35wkeA\n+{end}\n")
            .replace("OPENSSH", "PGP").replace("KEY-----", "KEY BLOCK-----");
        assert_eq!(box_patch(pgp.as_bytes()), b"+[redacted secret]\n+\n+\n");
    }

    #[test]
    fn short_binary_fragments_still_scrub_exact_values() {
        let needles = Needles::new(["example.8"]);
        let mut result = Vec::new();
        scrub_fragments(b"\xffexample.8\xfe", &needles, &mut result);
        assert_eq!(result, b"\xff[redacted secret]\xfe");
    }

    #[test]
    fn pulled_values_keep_line_breaks_if_a_vault_value_spans_lines() {
        let needles = Needles::new(["example\r\n123"]);
        let mut result = Vec::new();
        scrub_fragments(b"\xffexample\r\n123\xfe", &needles, &mut result);
        assert_eq!(result, b"\xff[redacted secret]\r\n\xfe");
    }

    /// Secret-shaped samples, assembled at run time from pieces.
    fn github() -> String {
        format!("{}_{}", "ghp", "Ab3".repeat(12))
    }
    fn aws() -> String {
        format!("{}{}", "AKIA", "QWERTY0123456789")
    }
    fn api_key() -> String {
        format!("{}-{}", "sk", "proj9x".repeat(5))
    }
    fn slack() -> String {
        format!("{}-{}", "xoxb", "1234567890-abcdef")
    }
    fn google() -> String {
        format!("{}{}", "AIza", "Sy0123456789abcdefghijklmnopqrstuvw")
    }
    fn jwt() -> String {
        format!(
            "{}.{}.{}",
            "eyJhbGciOiJIUzI1", "eyJzdWIiOiIxMjM0", "c2lnbmF0dXJlLXBhcnQ"
        )
    }
    pub(crate) fn pem() -> String {
        format!(
            "-----BEGIN OPENSSH {0} KEY-----\nb3BlbnNzaC1rZXk\n-----END OPENSSH {0} KEY-----",
            "PRIVATE"
        )
    }
    fn assignment() -> String {
        format!("db_{}=Hunter2Hunter2x", "password")
    }

    #[test]
    fn every_shape_is_found_with_its_range() {
        let salt = [7u8; 32];
        let none = Needles::default();
        let cases = [
            (github(), "GitHub token"),
            (aws(), "AWS access key"),
            (api_key(), "API key"),
            (slack(), "Slack token"),
            (google(), "Google API key"),
            (jwt(), "JSON web token"),
            (pem(), PRIVATE_KEY),
        ];
        for (value, kind) in &cases {
            let text = format!("output: {value} done");
            let hits = detect_with(&none, &salt, &text);
            assert_eq!(hits.len(), 1, "{kind}");
            assert_eq!(hits[0].kind, Kind::Shape(kind));
            assert_eq!(&text[hits[0].range.clone()], value.as_str());
            assert_eq!(hits[0].fingerprint, fingerprint_with(&salt, value));
        }
        let text = format!("then {} and go", assignment());
        let hits = detect_with(&none, &salt, &text);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, Kind::Shape(ASSIGNMENT));
        assert_eq!(&text[hits[0].range.clone()], "Hunter2Hunter2x");
        for clean in [
            "token: see the vault entry",
            "The password must be at least 12 characters.",
            "secret=${{ secrets.DEPLOY }}",
            "sk-learn is a library",
            "AKIA is the prefix of an AWS key",
        ] {
            assert!(detect_with(&none, &salt, clean).is_empty(), "{clean}");
        }
    }

    #[test]
    fn a_made_up_value_raises_nothing_and_a_part_of_one_does() {
        let none = Needles::default();
        let kinds = |text: &str| -> Vec<Kind> {
            let hits = detect_with(&none, &[0; 32], text);
            hits.into_iter().map(|h| h.kind).collect()
        };
        let key = |body: &str| {
            let label = ["PRIVATE", "KEY"].join(" ");
            format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----")
        };
        for value in [
            "ghp_example00000000000000000000000000000000",
            &["ghp_", "Example0000EXAMPLE0000example0000example"].concat(),
            "github_pat_example_0000000000000000",
            &["AKIA", "EXAMPLE000000000"].concat(),
            "sk-proj-example-0000-0000-0000",
            &["sk-ant-", "api03-example0000000000"].concat(),
            &["xoxb-", "0000-0000-example"].concat(),
            "eyJexample.example0000.example0000",
            "example-example-0000",
            "examplepassword1",
            "ExamplePassword12",
            "example-password-2",
            "ghp_example2",
            &key("example"),
            &key("example\nexample0000"),
            &key("example").replace('\n', "\\n"),
        ] {
            for text in [
                format!("token = \"{value}\""),
                format!("print(password={value})\\n"),
                format!("{{\\\"api_key\\\":\\\"{value}\\\"}}"),
                format!("see {value}."),
            ] {
                assert_eq!(kinds(&text), [], "{text}");
            }
        }
        let encoded = |text: &str| {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD.encode(text)
        };
        // Nothing beside the word, and nothing beside the value, excuses one.
        let real = assignment();
        let value = real.split_once('=').unwrap().1;
        for text in [
            format!("password=example{value}"),
            format!("password={value}example"),
            format!("password={}example{}", &value[..7], &value[7..]),
            format!("password=example-{value}-example0000"),
            format!("password=example0000)\\n{value}"),
            format!("{real} # example"),
            format!("example0000 {real}"),
            // Over two lines, and in base64.
            format!("password=example{}\n{}", &github()[4..24], &github()[24..]),
            format!("password={}", encoded(&format!("example{}", github()))),
            format!("token=https://example:{}@server.example", github()),
        ] {
            assert_eq!(kinds(&text), [Kind::Shape(ASSIGNMENT)], "{text}");
        }
        for text in [
            format!("example {}", github()),
            format!("{}example", github()),
            format!("ghp_example{}", &github()[4..]),
        ] {
            assert_eq!(kinds(&text), [Kind::Shape("GitHub token")], "{text}");
        }
        for body in [
            "example\nb3BlbnNzaC1rZXk",
            "exampleb3BlbnNzaC1rZXk",
            "0000",
            "",
        ] {
            assert_eq!(kinds(&key(body)), [Kind::Shape(PRIVATE_KEY)], "{body}");
        }
        let cut = key("example").replace("-----END", "");
        assert_eq!(kinds(&cut), [Kind::Shape(PRIVATE_KEY)]);
        // What the vault holds counts, whatever it looks like.
        let entry = Uuid::new_v4();
        let tag = Tag {
            entry,
            previous: false,
        };
        let value = "ghp_example0000";
        let held = Needles::tagged([(value, Some(tag))]);
        let text = format!("token = {value}");
        let kind = Kind::Vault {
            entry,
            previous: false,
        };
        assert_eq!(detect_with(&held, &[0; 32], &text)[0].kind, kind);
        assert_eq!(boundary(&held, &text, "")[0].0, kind);
        let value = "examplepassword1";
        let held = Needles::tagged([(
            value,
            Some(Tag {
                entry,
                previous: false,
            }),
        )]);
        let text = format!("token = {value}");
        assert_eq!(detect_with(&held, &[0; 32], &text)[0].kind, kind);
        assert_eq!(boundary(&held, &text, "")[0].0, kind);
    }

    #[test]
    fn warning_pattern_keeps_no_value_or_nested_key() {
        let marker = format!("{}/pending/1", Uuid::new_v4());
        let text = format!("--job_token={marker}");
        let hits = detect_with(&Needles::default(), &[0; 32], &text);
        assert_eq!(
            pattern(&text, &hits[0], 0),
            Some(json!({
                "rule": ASSIGNMENT, "key": "job_token", "shape": "uuid slash word slash digits"
            }))
        );
        let nested = format!("password=stage123token={marker}");
        let hits = detect_with(&Needles::default(), &[0; 32], &nested);
        assert_eq!(hits.len(), 2);
        assert!(pattern(&nested, &hits[1], hits[0].range.end).is_none());
        assert_ne!(value_shape("build.123"), value_shape("build-123"));
        assert_ne!(value_shape("build-123"), value_shape("123-build"));
    }

    #[test]
    fn a_vault_value_names_its_entry_and_wins_over_a_shape() {
        let salt = [1u8; 32];
        let entry = Uuid::new_v4();
        let value = github();
        let needles = Needles::tagged([(
            value.as_str(),
            Some(Tag {
                entry,
                previous: false,
            }),
        )]);
        let text = format!("token {value} and again {value}.");
        let hits = detect_with(&needles, &salt, &text);
        assert_eq!(hits.len(), 2);
        for hit in &hits {
            assert_eq!(
                hit.kind,
                Kind::Vault {
                    entry,
                    previous: false
                }
            );
            assert_eq!(&text[hit.range.clone()], value);
        }
        // An untagged needle (a research run's own list) is not a vault finding.
        let untagged = Needles::new([value.as_str()]);
        assert!(matches!(
            detect_with(&untagged, &salt, &text)[0].kind,
            Kind::Shape(_)
        ));
        // A padded stored value fingerprints like its trimmed form.
        let padded = format!("  {value}  ");
        let needles = Needles::tagged([(
            padded.as_str(),
            Some(Tag {
                entry,
                previous: true,
            }),
        )]);
        let hits = detect_with(&needles, &salt, &format!("x{padded}y"));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].fingerprint, fingerprint_with(&salt, &value));
    }

    #[test]
    fn no_value_in_any_output_or_debug_print() {
        let salt = [3u8; 32];
        let value = api_key();
        let entry = Uuid::new_v4();
        let needles = Needles::tagged([(
            value.as_str(),
            Some(Tag {
                entry,
                previous: false,
            }),
        )]);
        let text = format!("curl -H 'Authorization: Bearer {value}' {}", aws());
        let hits = detect_with(&needles, &salt, &text);
        let printed = format!("{hits:?}");
        assert!(!printed.contains(&value) && !printed.contains(&aws()));
        let sighting = Sighting {
            pattern: None,
            surface: "shell",
            detail: String::new(),
            direction: Direction::Command,
            passage: None,
        };
        assert!(!format!("{sighting:?}").contains(&value));
        // Cleaning removes shapes even without needles installed.
        let cleaned = clean(&format!("cat {} | grep {}", github(), assignment()), 80);
        assert!(!cleaned.contains(&github()) && !cleaned.contains("Hunter2"));
        assert!(cleaned.starts_with("cat … | grep"), "{cleaned}");
        assert_eq!(clean("a  b\n c", 3), "a …");
    }

    #[test]
    fn a_kept_command_shows_no_key_of_any_issuer() {
        // Whole, and cut off as an earlier version kept it.
        for (prefix, rest) in [
            ("glpat", "-x7Kq2mVb9TzR4wLcY8nD"),
            ("sk_live", "_51Hq8xKv2LmPz7RtYw3NbCd"),
            ("npm", "_a8Fk2Lm9Qx4Tz7Vb1Nc6Rd3Hs5Jw0Gy2Pe"),
            ("hf", "_QwErTyUiOpAsDfGhJkLzXcVbNmQwErTyUi"),
            ("dop_v1", "_4f9a2c7e1b8d"),
        ] {
            let key = format!("{prefix}{rest}");
            let cut = &key[..prefix.len() + 10];
            for text in [
                format!("deploy --token={key} now"),
                format!("git clone https://oauth2:{key}@example.com/a.git"),
                format!("export KEY='{cut}"),
            ] {
                let kept = clean(&text, 80);
                assert!(!kept.contains(&rest[..9]), "{kept}");
                assert_eq!(clean(&kept, 80), kept);
            }
        }
        let plain = "npm_config_cache=x npm ci && hf_hub_download sk-learn-contrib SG.md";
        assert_eq!(clean(plain, 80), plain);
    }

    #[test]
    fn fingerprints_are_stable_per_salt_and_differ_across_salts() {
        let value = github();
        let a = fingerprint_with(&[1; 32], &value);
        assert_eq!(a, fingerprint_with(&[1; 32], &value));
        assert_eq!(a.len(), 12);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(a, fingerprint_with(&[2; 32], &value));
        assert_ne!(a, fingerprint_with(&[1; 32], &aws()));
    }

    #[test]
    fn the_salt_file_is_private_and_reused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SALT_FILE);
        assert!(load_salt(&path).is_none());
        let salt = random_salt();
        write_salt(&path, &salt).unwrap();
        assert_eq!(load_salt(&path), Some(salt));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // Never overwritten: fingerprints stay stable across restarts.
        assert!(write_salt(&path, &random_salt()).is_err());
        assert_eq!(load_salt(&path), Some(salt));
    }

    #[test]
    fn one_sighting_per_run_place_and_secret() {
        let mut recent = Recent::new();
        let run = Uuid::new_v4();
        assert!(recent.first((run, "a".into(), "answer")));
        assert!(!recent.first((run, "a".into(), "answer")));
        assert!(recent.first((run, "a".into(), "check")));
        assert!(recent.first((Uuid::new_v4(), "a".into(), "answer")));
    }

    #[tokio::test]
    async fn scope_flows_through_within_and_explicit_parts_win() {
        let run = Uuid::new_v4();
        let chat = Uuid::new_v4();
        assert_eq!(current(), Scope::default());
        within(Scope::run(run), async {
            let at = At::new("answer", Direction::Model);
            assert_eq!(at.scope.run, Some(run));
            let at = at.scope(Scope {
                chat: Some(chat),
                ..Scope::default()
            });
            assert_eq!((at.scope.run, at.scope.chat), (Some(run), Some(chat)));
        })
        .await;
        // Not started: a scan point is a no-op.
        seen(At::new("answer", Direction::Model), &github());
    }
}
