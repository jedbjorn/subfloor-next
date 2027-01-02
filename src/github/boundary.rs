//! The check on everything the host sends to GitHub, made on exactly what is
//! sent, just before it is sent: the commits of a push (each unsent one, with
//! its messages and file names, not only the final tree) and every text of an
//! API write.
//!
//! A value from the vault is always refused. A real key the vault does not
//! know (its issuer's exact format, `vault::detect::boundary`) is refused
//! until a person allows that value in that repository. Placeholders and
//! values that are public by design pass. Content GitHub already has is not
//! read again. Nothing here keeps, logs or returns a value: a finding is a
//! place, a kind and, where a person can allow it, a keyed digest.
//!
//! Private details (`private`) count too, unless GitHub says the repository
//! is private. In a text the host sends they are replaced by a stand-in and
//! nothing stops. In files they are dealt with before review: the host
//! changes prose itself (`prose`), DEV the rest. A push that still has one is
//! refused like one with a key.
pub(crate) mod private;
mod prose;
pub(crate) mod words;

use super::broker::Repository;
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    changes::{self, About},
    conflict, missing,
    runner::Job,
    vault::{
        detect::{self, Kind},
        scrub::{Needles, REDACTED},
    },
};
use anyhow::{Context, Result, ensure};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use private::{Known, StandIns};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::Path as FsPath,
    sync::Arc,
};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use uuid::Uuid;

/// Findings named at most; the refusal stands whatever the count.
const LISTED: usize = 50;
/// Text checked at a time, and what the next piece repeats of it, so a key
/// or a vault value across the cut is still whole once.
const WINDOW: usize = 4 << 20;
const OVERLAP: usize = 128 << 10;
/// Minutes GitHub's word on whether a repository is private counts.
const SEEN: i32 = 10;
/// The most of DEV's answer that is kept, in bytes.
const SAID: usize = 2000;

/// One value found in what would be sent. Never the value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Finding {
    /// A file, or what else holds it, such as "commit message".
    pub place: String,
    pub line: Option<usize>,
    /// The unsent commit that adds it, when the final files do not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// What kind of key it looks like, or of private detail it is. None for a
    /// vault value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Uuid>,
    /// The vault entry's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The member whose entry it is. None for the server owner's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// What Allow stores, for an unknown key or a private detail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// What to write instead of a private detail. None for a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stand_in: Option<String>,
}

/// Identities already reported by the fixed checks for a release file.
pub(crate) type Reported = HashSet<(Option<Uuid>, Option<String>)>;

impl Finding {
    /// `src/app.ts:12: vault value "Deploy key"`.
    fn line(&self, names: bool) -> String {
        let mut out = self.place.clone();
        if let Some(line) = self.line {
            out += &format!(":{line}");
        }
        if let Some(commit) = &self.commit {
            out += &format!(" in unsent commit {commit}");
        }
        out + ": " + &self.what(names)
    }

    fn what(&self, names: bool) -> String {
        match (&self.kind, &self.name) {
            (Some(kind), _) if self.stand_in.is_some() => {
                let stand_in = self.stand_in.as_deref().unwrap_or_default();
                format!("{kind}, use {stand_in}")
            }
            (Some(kind), _) => {
                let form = detect::form(kind);
                format!("looks like a real {kind}. For a made-up one write {form}")
            }
            (None, Some(name)) if names => format!("the vault value \"{name}\""),
            _ => "a vault value".into(),
        }
    }
}

/// One line for an error or a log: how many, never what.
pub(crate) fn refused(findings: &[Finding]) -> String {
    match findings {
        [one] => format!("Not sent to GitHub. {}.", one.line(false)),
        many => format!("Not sent to GitHub. {} {} found.", many.len(), held(many)),
    }
}

/// What these are, in two or three words.
fn held(findings: &[Finding]) -> &'static str {
    let details = findings.iter().filter(|f| f.stand_in.is_some()).count();
    match details {
        0 => "secrets",
        n if n == findings.len() => "private details",
        _ => "secrets and private details",
    }
}

/// The few words the run shows while its draft pull request is held.
pub(crate) fn note(findings: &[Finding]) -> &'static str {
    match held(findings) {
        "private details" => "Draft PR held · private details found",
        _ => "Draft PR held · possible secret found",
    }
}

/// What DEV is doing about them.
pub(crate) fn task(findings: &[Finding]) -> &'static str {
    match held(findings) {
        "private details" => "DEV is taking private details out",
        _ => "DEV is taking a secret out",
    }
}

/// How a receipt starts. A pull request for a repair keeps the title and
/// summary of the work it repairs (`open::approved`).
pub(super) const RECEIPT: &str = "GitHub check:";

/// What the agent is told: where, what kind, and the repair.
pub(crate) fn receipt(findings: &[Finding]) -> String {
    let mut out = format!("{RECEIPT} not sent, it holds {}.\n", held(findings));
    for finding in findings.iter().take(LISTED) {
        out += &format!("- {}\n", finding.line(true));
    }
    if findings.len() > LISTED {
        out += &format!("- and {} more\n", findings.len() - LISTED);
    }
    if findings.iter().any(|f| f.stand_in.is_none()) {
        out += "Take each value out, other copies too, and read it from the environment or the vault. A test takes a made-up one: examplepassword1 or examplepassword2. Never print a value.\n";
    }
    if findings.iter().any(|f| f.stand_in.is_some()) {
        out += "The repository is public. Put the stand-in in place of each private detail, other copies too, and keep the code working. Never print the detail.\n";
    }
    if findings.iter().any(|f| f.commit.is_some()) {
        out += "A value in an unsent commit also has to leave that commit.\n";
    }
    if findings
        .iter()
        .any(|f| f.kind.is_some() && f.stand_in.is_none())
    {
        out +=
            "If one is not a real key, leave it and say why. A person can allow it. You cannot.\n";
    } else if findings.iter().any(|f| f.kind.is_some()) {
        out += "If one has to stay, leave it and say why. A person can allow it. You cannot.\n";
    }
    out
}

/// The same once more, for private details DEV left in: it can say why.
pub(crate) fn reminder(findings: &[Finding]) -> String {
    let mut out = format!("{RECEIPT} not sent, these private details are still there.\n");
    for finding in findings.iter().take(LISTED) {
        out += &format!("- {}\n", finding.line(true));
    }
    if findings.len() > LISTED {
        out += &format!("- and {} more\n", findings.len() - LISTED);
    }
    out + "Put the stand-ins in. If one has to stay, leave it and say why with sc work keep \"WHY\", in a sentence or two: a person reads that and decides. Never print the detail.\n"
}

const UNREAD: &str = "Couldn't run the secret check. Nothing was sent.";

/// GitHub's last word on whether this repository is private, and whether it
/// is recent enough to go by.
async fn said(repo: &Repository<'_>) -> (Option<bool>, bool) {
    sqlx::query_as(
        "SELECT private,coalesce(private_at>now()-$2*interval '1 minute',false)
         FROM github_projects WHERE project_id=$1",
    )
    .bind(repo.project)
    .bind(SEEN)
    .fetch_optional(repo.db)
    .await
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// Whether GitHub says this repository is private. Read again when its last
/// word is some minutes old. Not known counts as public.
async fn hidden(repo: &Repository<'_>) -> bool {
    let saved = match said(repo).await {
        (Some(private), true) => return private,
        (saved, _) => saved,
    };
    asked(repo).await.or(saved).unwrap_or(false)
}

/// What GitHub says about it right now, if it answers.
pub(crate) async fn asked(repo: &Repository<'_>) -> Option<bool> {
    let read = tokio::time::timeout(std::time::Duration::from_secs(10), repo.describe());
    match read.await {
        Ok(Ok(described)) => Some(described["private"] == true),
        _ => None,
    }
}

/// The check for one repository, with the vault values, private details and
/// allowed digests it needs. Loaded just before each use.
#[derive(Clone)]
pub(crate) struct Checker {
    needles: Arc<Needles>,
    /// None for a repository GitHub calls private: only secrets count there.
    private: Option<Arc<Known>>,
    allowed: HashSet<String>,
    repository: String,
}

enum What {
    Vault(Uuid),
    Key(&'static str),
    /// A private detail and its stand-in.
    Detail(&'static str, String),
}

struct Match {
    what: What,
    range: Range<usize>,
    digest: Option<String>,
}

impl Match {
    fn detail(&self) -> bool {
        matches!(self.what, What::Detail(..))
    }
}

impl Checker {
    /// Fails with one line for the person when the vault is locked or cannot
    /// be read: what it holds is then unknown, so nothing may be sent.
    pub(crate) async fn load(repo: &Repository<'_>) -> Result<Self, String> {
        Self::load_as(repo, hidden(repo).await).await
    }

    /// The same for words about to be sent: what they hold is private only if
    /// GitHub says so now, not some minutes ago.
    pub(crate) async fn sending(repo: &Repository<'_>, texts: &[&str]) -> Result<Self, String> {
        let checker = Self::load(repo).await?;
        if checker.private.is_some() {
            return Ok(checker);
        }
        let public = Self::load_as(repo, false).await?;
        let holds = |text: &&str| public.matches(text, "").iter().any(Match::detail);
        if texts.iter().any(holds) && asked(repo).await != Some(true) {
            return Ok(public);
        }
        Ok(checker)
    }

    /// The check of a repository that GitHub just called public.
    pub(crate) async fn public(repo: &Repository<'_>) -> Result<Self, String> {
        Self::load_as(repo, false).await
    }

    async fn load_as(repo: &Repository<'_>, hidden: bool) -> Result<Self, String> {
        let (db, repository) = (repo.db, repo.name);
        let needles = crate::vault::scrub::complete()
            .await
            .map_err(|reason| format!("{reason} Nothing goes to GitHub until then."))?;
        let allowed = sqlx::query_scalar("SELECT digest FROM github_allowed WHERE repository=$1")
            .bind(repository.to_ascii_lowercase())
            .fetch_all(db)
            .await
            .map_err(|_| UNREAD)?;
        let private = if hidden {
            None
        } else {
            let known = Known::load(db, repo.project, repository).await;
            Some(Arc::new(known.map_err(|_| UNREAD)?))
        };
        Ok(Self {
            needles,
            private,
            allowed: allowed.into_iter().collect(),
            repository: repository.to_owned(),
        })
    }

    /// A check that knows these vault values.
    #[cfg(test)]
    pub(crate) fn sample(values: &[&str]) -> Self {
        let tag = crate::vault::scrub::Tag {
            entry: Uuid::nil(),
            previous: false,
        };
        Self {
            needles: Arc::new(Needles::tagged(values.iter().map(|v| (*v, Some(tag))))),
            private: None,
            allowed: HashSet::new(),
            repository: "example/calculator".into(),
        }
    }

    /// The same that also knows some private details of a server.
    #[cfg(test)]
    pub(crate) fn sample_public(values: &[&str]) -> Self {
        let mut checker = Self::sample(values);
        checker.private = Some(Arc::new(private::tests::known()));
        checker
    }

    fn matches(&self, text: &str, path: &str) -> Vec<Match> {
        self.matches_as(text, path, &mut StandIns::default())
    }

    /// What `text` holds, in its order, with the stand-ins given so far.
    fn matches_as(&self, text: &str, path: &str, names: &mut StandIns) -> Vec<Match> {
        let mut found: Vec<Match> = detect::boundary(&self.needles, text, path)
            .into_iter()
            .map(|(kind, range)| match kind {
                Kind::Vault { entry, .. } => Match {
                    what: What::Vault(entry),
                    range,
                    digest: None,
                },
                Kind::Shape(kind) => Match {
                    what: What::Key(kind),
                    digest: Some(detect::allow_digest(&self.repository, &text[range.clone()])),
                    range,
                },
            })
            .collect();
        let secrets = found.len();
        for hit in self
            .private
            .iter()
            .flat_map(|known| known.find(text, names))
        {
            let inside = |m: &Match| m.range.start < hit.range.end && hit.range.start < m.range.end;
            if !found[..secrets].iter().any(inside) {
                found.push(Match {
                    what: What::Detail(hit.kind, hit.stand_in),
                    range: hit.range,
                    digest: Some(detect::allow_digest(&self.repository, &hit.value)),
                });
            }
        }
        found.retain(|m| m.digest.as_ref().is_none_or(|d| !self.allowed.contains(d)));
        found.sort_by_key(|m| m.range.start);
        found
    }

    /// The same, and values that only show without the zero bytes of text in
    /// two-byte characters, or that differ in how their lines end.
    fn everywhere(&self, text: &str, path: &str, names: &mut StandIns) -> Vec<Match> {
        let mut found = self.matches_as(text, path, names);
        for dropped in ['\0', '\r'] {
            if text.contains(dropped) {
                let short = text.replace(dropped, "");
                let mut hits = self.matches_as(&short, path, names);
                if !hits.is_empty() {
                    let gone = gone(text, dropped);
                    for hit in &mut hits {
                        hit.range = original(&gone, &hit.range);
                    }
                    found.extend(hits);
                }
            }
        }
        found
    }

    /// `text` with a numbered mark for everything this check finds in it.
    pub(crate) fn hide(&self, text: &str, path: &str, marks: &mut Marks) -> String {
        let found = self.everywhere(text, path, &mut StandIns::default());
        cover(text, 0..text.len(), &marks.hits(&found), FAKE)
    }

    /// Mask a whole file while keeping the original line boundaries.
    pub(crate) fn hide_lines(&self, text: &str, path: &str, marks: &mut Marks) -> Vec<String> {
        let found = self.everywhere(text, path, &mut StandIns::default());
        let hits = marks.hits(&found);
        let (mut from, mut first) = (0, 0);
        text.split_inclusive('\n')
            .map(|line| {
                let to = from + line.len();
                while hits.get(first).is_some_and(|(range, _)| range.end <= from) {
                    first += 1;
                }
                let remaining = &hits[first..];
                let end = remaining.partition_point(|(range, _)| range.start < to);
                let shown = cover(text, from..to, &remaining[..end], FAKE);
                from = to;
                shown.trim_end_matches(['\n', '\r']).to_owned()
            })
            .collect()
    }

    /// Concrete audit values and their marked context in a piece of text.
    pub(crate) fn audit_values(
        &self,
        text: &str,
        path: &str,
        lines: &[(usize, usize, bool)],
        starts: Range<usize>,
        marks: &mut Marks,
        reported: Option<&Reported>,
    ) -> Vec<Candidate> {
        let (found, details) = self.value_scan(text, path, &mut StandIns::default());
        candidates(text, details, lines, starts, &found, marks, reported)
    }

    pub(crate) fn prepare_file_values(&self, text: &str, path: &str) -> PreparedValues {
        PreparedValues {
            found: self.everywhere(text, path, &mut StandIns::default()),
            details: private::concrete(text, false),
        }
    }

    fn value_scan(
        &self,
        text: &str,
        path: &str,
        names: &mut StandIns,
    ) -> (Vec<Match>, Vec<(&'static str, Range<usize>)>) {
        let mut check = || self.everywhere(text, path, names);
        let extract = || private::concrete(text, matches!(path, "commit author" | "committer"));
        if text.len() >= 1 << 20 {
            std::thread::scope(|scope| {
                let check = scope.spawn(check);
                let details = extract();
                (check.join().expect("fixed audit checks"), details)
            })
        } else {
            (check(), extract())
        }
    }

    /// The same for text that has its marks already, checked again right
    /// before a model gets it: the vault may hold more by now.
    pub(crate) fn hide_again(&self, text: &str, path: &str, marks: &mut Marks) -> String {
        let found = self.everywhere(text, path, &mut StandIns::default());
        cover(text, 0..text.len(), &marks.hits(&found), MARK)
    }

    /// What this check makes of one value by itself.
    pub(crate) fn mark(&self, value: &str) -> Option<Mark> {
        let found = self.matches(value, "");
        found.first().map(Mark::of)
    }

    pub(crate) fn digest(&self, value: &str) -> String {
        detect::allow_digest(&self.repository, value)
    }

    /// Whether a person said that this value may stand in the repository.
    pub(crate) fn allows(&self, digest: &str) -> bool {
        self.allowed.contains(digest)
    }

    /// Text the host sends, with every secret taken out and every private
    /// detail replaced: a pull request then opens instead of stopping on its
    /// own summary.
    pub(crate) fn redact(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut done = 0;
        for found in self.matches(text, "") {
            if found.range.start >= done {
                out.push_str(&text[done..found.range.start]);
                out.push_str(match &found.what {
                    What::Detail(_, stand_in) => stand_in,
                    _ => REDACTED,
                });
            }
            done = done.max(found.range.end);
        }
        out.push_str(&text[done..]);
        out
    }

    /// Findings in one text that is sent as it is.
    pub(crate) fn text(&self, place: &str, text: &str) -> Vec<Finding> {
        self.matches(text, "")
            .into_iter()
            .map(|found| {
                let line = 1 + text[..found.range.start].matches('\n').count();
                finding(place.to_owned(), Some(line), None, &found)
            })
            .collect()
    }

    /// Findings in a built file: every secret, and the private details that
    /// are this server's own. What other people wrote in the libraries it was
    /// built from is theirs. Each detail comes with its value, for the caller
    /// to look up in the project's published files.
    pub(crate) fn built(&self, place: &str, text: &str) -> Vec<(Finding, Option<String>)> {
        let mut out: Vec<(Finding, Option<String>)> = detect::boundary(&self.needles, text, place)
            .into_iter()
            .map(|(kind, range)| {
                let (what, digest) = match kind {
                    Kind::Vault { entry, .. } => (What::Vault(entry), None),
                    Kind::Shape(kind) => (
                        What::Key(kind),
                        Some(detect::allow_digest(&self.repository, &text[range.clone()])),
                    ),
                };
                let found = Match {
                    what,
                    range,
                    digest,
                };
                (finding(place.to_owned(), None, None, &found), None)
            })
            .collect();
        if let Some(known) = &self.private {
            for hit in known.find(text, &mut StandIns::default()) {
                if !known.ours(&hit) {
                    continue;
                }
                let found = Match {
                    what: What::Detail(hit.kind, hit.stand_in),
                    range: hit.range,
                    digest: Some(detect::allow_digest(&self.repository, &hit.value)),
                };
                out.push((
                    finding(place.to_owned(), None, None, &found),
                    Some(hit.value),
                ));
            }
        }
        out.retain(|(f, _)| f.digest.as_ref().is_none_or(|d| !self.allowed.contains(d)));
        out
    }

    /// This check for text beside `known`, which GitHub already shows: a
    /// private detail in there is left alone.
    pub(crate) fn beside(&self, known: &str) -> Self {
        let mut checker = self.clone();
        checker
            .allowed
            .extend(self.details("", known).into_iter().filter_map(|f| f.digest));
        checker
    }

    /// The private details in one text, each once.
    fn details(&self, place: &str, text: &str) -> Vec<Finding> {
        let mut seen = HashSet::new();
        self.text(place, text)
            .into_iter()
            .filter(|f| f.stand_in.is_some() && seen.insert(f.digest.clone()))
            .map(|f| Finding { line: None, ..f })
            .collect()
    }

    /// This check for the repository as GitHub just described it. None when
    /// that is public and the check does not know what is private.
    pub(super) fn fitting(&self, described: &Value) -> Option<Self> {
        let mut checker = self.clone();
        if described["private"] == true {
            checker.private = None;
            return Some(checker);
        }
        self.private.is_some().then_some(checker)
    }

    /// Findings in what a patch adds.
    #[cfg(test)]
    pub(crate) async fn patch(&self, patch: &str) -> Result<Vec<Finding>> {
        let mut scan = Scan::new(self);
        scan.read(patch.as_bytes()).await?;
        Ok(scan.findings)
    }
}

// ---------------------------------------------------------------------------
// The Release audit: the text it reads carries numbers for what is hidden.

/// One hidden value, never the value itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Mark {
    pub entry: Option<Uuid>,
    pub digest: Option<String>,
    /// None for a vault value.
    pub kind: Option<String>,
    /// A private detail of this server.
    pub detail: bool,
}

impl Mark {
    fn of(found: &Match) -> Self {
        let (entry, kind) = match &found.what {
            What::Vault(entry) => (Some(*entry), None),
            What::Key(kind) | What::Detail(kind, _) => (None, Some((*kind).to_owned())),
        };
        Self {
            entry,
            digest: found.digest.clone(),
            kind,
            detail: found.detail(),
        }
    }
}

/// The marks given so far: number 1 is the first. One value has one number,
/// and all look the same.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Marks {
    pub list: Vec<Mark>,
    #[serde(skip)]
    known: HashMap<(Option<Uuid>, Option<String>), usize>,
}

impl Marks {
    /// The marks read back from the audit's folder.
    pub(crate) fn from(list: Vec<Mark>) -> Self {
        let numbered = list.iter().zip(1..);
        let known = numbered
            .map(|(m, n)| ((m.entry, m.digest.clone()), n))
            .collect();
        Self { list, known }
    }

    fn number(&mut self, found: &Match) -> usize {
        let mark = Mark::of(found);
        let next = self.list.len() + 1;
        let key = (mark.entry, mark.digest.clone());
        let number = *self.known.entry(key).or_insert(next);
        if number == next {
            self.list.push(mark);
        }
        number
    }

    fn hits(&mut self, found: &[Match]) -> Vec<(Range<usize>, usize)> {
        let mut hits: Vec<_> = found
            .iter()
            .map(|m| (m.range.clone(), self.number(m)))
            .collect();
        hits.sort_by_key(|(r, _)| (r.start, r.end));
        hits
    }
}

/// How a mark begins, and what becomes of text that only looks like one.
pub(crate) const MARK: &str = "[hidden ";
const FAKE: &str = "[hidden: ";

/// This part of `text` with its `hits`, in their order, replaced by marks.
/// One that began before the part is covered without another mark. What looked
/// like a mark before becomes `same`.
fn cover(text: &str, part: Range<usize>, hits: &[(Range<usize>, usize)], same: &str) -> String {
    let mut out = String::with_capacity(part.len());
    let say = |out: &mut String, text: &str| out.push_str(&text.replace(MARK, same));
    let mut done = part.start;
    for (hit, number) in hits {
        if hit.end <= done || hit.start >= part.end {
            continue;
        }
        if hit.start >= done {
            say(&mut out, &text[done..hit.start]);
            out += &format!("{MARK}{number}]");
        }
        done = hit.end.min(part.end);
    }
    say(&mut out, &text[done..part.end]);
    out
}

pub(crate) const BARE_HOST: &str = "bare host";
pub(crate) const URL_HOST: &str = "host from URL";

/// A concrete value and marked context at its first line.
pub(crate) struct Candidate {
    pub kind: &'static str,
    pub value: String,
    pub line: usize,
    pub context: Vec<(usize, bool, String)>,
    pub excerpt: String,
}

/// Matches gathered without assigning shared marks, so file windows can be
/// scanned independently and numbered in order afterward.
pub(crate) struct PreparedValues {
    found: Vec<Match>,
    details: Vec<(&'static str, Range<usize>)>,
}

impl PreparedValues {
    pub(crate) fn candidates(
        self,
        text: &str,
        lines: &[(usize, usize, bool)],
        starts: Range<usize>,
        marks: &mut Marks,
        reported: Option<&Reported>,
    ) -> Vec<Candidate> {
        candidates(
            text,
            self.details,
            lines,
            starts,
            &self.found,
            marks,
            reported,
        )
    }
}

fn candidates(
    text: &str,
    details: Vec<(&'static str, Range<usize>)>,
    lines: &[(usize, usize, bool)],
    starts: Range<usize>,
    found: &[Match],
    marks: &mut Marks,
    reported: Option<&Reported>,
) -> Vec<Candidate> {
    if lines.is_empty() || details.is_empty() && (reported.is_none() || found.is_empty()) {
        return Vec::new();
    }
    let hits = marks.hits(found);
    // Sort order gives a bound on starts. Prefix maxima give a second bound
    // on ends, including matches nested inside longer ones.
    let ends: Vec<_> = hits
        .iter()
        .scan(0, |end, (range, _)| {
            *end = (*end).max(range.end);
            Some(*end)
        })
        .collect();
    let overlapping = |range: &Range<usize>| {
        let end = hits.partition_point(|(hit, _)| hit.start < range.end);
        let start = ends[..end].partition_point(|&end| end <= range.start);
        &hits[start..end]
    };
    let at = |n: usize| lines.get(n).map_or(text.len(), |(at, ..)| *at);
    let shown = |range: Range<usize>| {
        let hits = overlapping(&range);
        cover(text, range, hits, FAKE)
    };
    let mut listed = HashSet::new();
    let hidden = found.iter().filter_map(|hit| {
        let reported = reported?;
        if !starts.contains(&hit.range.start) {
            return None;
        }
        let entry = match hit.what {
            What::Vault(entry) => Some(entry),
            _ => None,
        };
        if reported.contains(&(entry, hit.digest.clone())) {
            return None;
        }
        let number = marks.number(hit);
        listed
            .insert((hit.range.start, number))
            .then(|| ("hidden detail", hit.range.clone(), Some(number)))
    });
    details
        .into_iter()
        .map(|(kind, range)| (kind, range, None))
        .chain(hidden)
        .filter_map(|(kind, range, number)| {
            if !starts.contains(&range.start) || number.is_none() && !overlapping(&range).is_empty()
            {
                return None;
            }
            let n = lines
                .partition_point(|(at, ..)| *at <= range.start)
                .saturating_sub(1);
            let (_, line, added) = lines[n];
            if !added {
                return None;
            }
            let end = at(n + 1);
            let focus = text.floor_char_boundary((range.start + 800).min(end));
            let first = text.ceil_char_boundary(at(n).max(range.start.saturating_sub(60)));
            let excerpt = shown(first..focus)
                .trim_end_matches(['\r', '\n'])
                .chars()
                .take(200)
                .collect();
            let context = (n.saturating_sub(2)..(n + 3).min(lines.len()))
                .map(|i| {
                    let from = if i == n { first } else { at(i) };
                    let to = text.floor_char_boundary(at(i + 1).min(from + 4_000));
                    (
                        lines[i].1,
                        lines[i].2,
                        shown(from..to).trim_end_matches(['\r', '\n']).to_owned(),
                    )
                })
                .collect();
            Some(Candidate {
                kind,
                value: number.map_or_else(
                    || text[range].replace(MARK, FAKE),
                    |n| format!("{MARK}{n}]"),
                ),
                line,
                context,
                excerpt,
            })
        })
        .collect()
}

/// Where candidates stand, with the same identifiers as their source text.
pub(crate) struct CandidatePlace<'a> {
    pub place: &'a str,
    pub commit: Option<&'a str>,
    pub blob: Option<&'a str>,
    pub file: bool,
}

/// One piece of what a history adds, as the audit's model may read it.
pub(crate) struct Piece {
    pub commit: String,
    pub time: i64,
    /// "commit message", "commit author", "committer" or the file's path,
    /// with marks for what its name holds.
    pub place: String,
    pub file: bool,
    /// The whole file, by Git's ID.
    pub blob: Option<String>,
    /// Number, whether the line is added, and the line. None for a text too
    /// large to hand over.
    pub lines: Option<Vec<(usize, bool, String)>>,
}

/// Who takes what a `Scan` finds and reads, as it goes.
pub(crate) trait Taker: Send {
    fn finding(&mut self, finding: Finding);
    fn marks(&mut self) -> &mut Marks;
    fn piece(&mut self, piece: Piece);
    fn repository_lines(&mut self, lines: &str);
    fn candidates(&mut self, place: CandidatePlace<'_>, values: Vec<Candidate>);
}

fn finding(place: String, line: Option<usize>, commit: Option<String>, found: &Match) -> Finding {
    let (kind, entry, stand_in) = match &found.what {
        What::Vault(entry) => (None, Some(*entry), None),
        What::Key(kind) => (Some(kind), None, None),
        What::Detail(kind, stand_in) => (Some(kind), None, Some(stand_in.clone())),
    };
    Finding {
        place,
        line,
        commit,
        kind: kind.map(|kind| (*kind).to_owned()),
        entry,
        name: None,
        holder: None,
        digest: found.digest.clone(),
        stand_in,
    }
}

/// Add the vault entries' names. A member's entry is named in their own
/// `run` only: to everyone else it is "a vault value".
pub(crate) async fn name(db: &PgPool, run: Uuid, findings: &mut [Finding]) -> sqlx::Result<()> {
    let ids: Vec<Uuid> = findings.iter().filter_map(|f| f.entry).collect();
    if ids.is_empty() {
        return Ok(());
    }
    let names: HashMap<Uuid, (String, Option<String>)> =
        sqlx::query_as::<_, (Uuid, String, String)>(
            "SELECT v.id,left(v.name,80),v.owner_login FROM vault_entries v
             WHERE v.id=ANY($1) AND (v.owner_login=$3 OR v.owner_login=(SELECT c.owner_login
                FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$2))",
        )
        .bind(ids)
        .bind(run)
        .bind(LOCAL)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|(id, name, owner)| (id, (name, (owner != LOCAL).then_some(owner))))
        .collect();
    for finding in findings {
        if let Some((name, holder)) = finding.entry.and_then(|id| names.get(&id).cloned()) {
            finding.name = Some(name);
            finding.holder = holder;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Before review: tell the agent in the same turn.

/// What a reviewed run would send so far, looked at before its review. The
/// push makes the binding check later; when this one cannot run, it finds
/// nothing.
#[derive(Default)]
pub(crate) struct Preflight {
    checker: Option<Checker>,
    /// Private details in prose, the host's to replace (`tidy`).
    ours: Vec<Finding>,
    /// What DEV has to take out of its changes itself.
    pub left: Vec<Finding>,
}

/// Look at what this tree adds, read as the push will read it.
pub(crate) async fn preflight(
    db: &PgPool,
    run: Uuid,
    job: &Job,
    tree: &str,
) -> sqlx::Result<Preflight> {
    let mut found = early(db, run, job, tree).await.unwrap_or_else(|e| {
        eprintln!("The early secret check did not run: {e}");
        Preflight::default()
    });
    if found.left.iter().any(|f| f.stand_in.is_some()) {
        // DEV said already why these stay: a person decides.
        let settled = answered(db, run).await?;
        let same = |f: &Finding, s: &Finding| s.place == f.place && s.digest == f.digest;
        found.left.retain(|f| {
            f.stand_in.is_none() || !settled.iter().flat_map(|a| &a.findings).any(|s| same(f, s))
        });
    }
    name(db, run, &mut found.left).await?;
    Ok(found)
}

async fn early(db: &PgPool, run: Uuid, job: &Job, tree: &str) -> Result<Preflight> {
    let bound: Option<(Uuid, i64, String)> = sqlx::query_as(
        "SELECT g.project_id,g.revision,g.repository FROM runs r
         JOIN conversations c ON c.id=r.conversation_id
         JOIN github_projects g ON g.project_id=c.project_id
         WHERE r.id=$1 AND g.repository<>''",
    )
    .bind(run)
    .fetch_optional(db)
    .await?;
    let Some((project, revision, name)) = bound else {
        return Ok(Preflight::default());
    };
    let repo = Repository {
        db,
        project,
        revision,
        name: &name,
    };
    // GitHub is asked only when something hangs on its answer.
    let known = said(&repo).await == (Some(true), true);
    let mut checker = Checker::load_as(&repo, known)
        .await
        .map_err(anyhow::Error::msg)?;
    let mut scan = Scan::new(&checker);
    crate::runner::added(job, tree, |pipe| scan.read(pipe)).await?;
    let mut findings = scan.findings;
    if findings.iter().any(|f| f.stand_in.is_some()) && hidden(&repo).await {
        checker.private = None;
        findings.retain(|f| f.stand_in.is_none());
    }
    let (ours, left) = prose::split(&job.worktree, &checker, findings).await;
    Ok(Preflight {
        checker: Some(checker),
        ours,
        left,
    })
}

/// Put the stand-ins into the prose files of this worktree. Whether a file
/// changed: then the candidate is a new one.
pub(crate) async fn tidy(db: &PgPool, run: Uuid, root: &FsPath, found: Preflight) -> Result<bool> {
    let Some(checker) = &found.checker else {
        return Ok(false);
    };
    let replaced = prose::replace(root, checker, found.ours).await?;
    if replaced.is_empty() {
        return Ok(false);
    }
    // A later round can replace the same detail in the same file again.
    sqlx::query(
        "INSERT INTO github_replaced(run_id,files) VALUES ($1,$2)
         ON CONFLICT (run_id) DO UPDATE SET files=github_replaced.files||excluded.files",
    )
    .bind(run)
    .bind(sqlx::types::Json(&replaced))
    .execute(db)
    .await?;
    Ok(true)
}

/// Private details DEV left in after it was told twice, and why.
#[derive(Serialize, Deserialize)]
struct Answer {
    findings: Vec<Finding>,
    reason: String,
}

/// Keep DEV's reason for the person who decides. It loses what it must not
/// say, like every text on its way out.
pub(crate) async fn answer(
    db: &PgPool,
    run: Uuid,
    found: &Preflight,
    said: &str,
) -> sqlx::Result<()> {
    let left = found.left.iter().filter(|f| f.stand_in.is_some());
    let findings: Vec<Finding> = left.cloned().collect();
    let (Some(checker), false) = (&found.checker, findings.is_empty()) else {
        return Ok(());
    };
    let mut reason = checker.redact(said.trim()).replace('\0', "");
    if reason.len() > SAID {
        reason.truncate(reason.floor_char_boundary(SAID));
        reason.push('…');
    }
    sqlx::query(
        "INSERT INTO github_replaced(run_id,answers) VALUES ($1,$2)
         ON CONFLICT (run_id) DO UPDATE SET answers=github_replaced.answers||excluded.answers",
    )
    .bind(run)
    .bind(sqlx::types::Json([Answer { findings, reason }]))
    .execute(db)
    .await?;
    Ok(())
}

/// DEV's answers in a run's work, its units' included.
async fn answered(db: &PgPool, run: Uuid) -> sqlx::Result<Vec<Answer>> {
    let rows: Vec<sqlx::types::Json<Vec<Answer>>> = sqlx::query_scalar(
        "SELECT x.answers FROM github_replaced x JOIN runs r ON r.id=x.run_id
         WHERE (r.id=$1 OR r.sprint_run=$1) AND x.answers<>'[]' ORDER BY r.created_at,r.id",
    )
    .bind(run)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().flat_map(|r| r.0).collect())
}

// ---------------------------------------------------------------------------
// What was replaced, for the person to see.

/// Keep what was replaced in the texts of this run's pull request.
pub(super) async fn sent(
    db: &PgPool,
    run: Uuid,
    checker: &Checker,
    texts: &[(&str, &str)],
) -> sqlx::Result<()> {
    let found: Vec<Finding> = texts
        .iter()
        .flat_map(|(place, text)| checker.details(place, text))
        .collect();
    sqlx::query(
        "INSERT INTO github_replaced(run_id,texts) SELECT $1,$2
         WHERE $2<>'[]'::jsonb OR EXISTS(SELECT FROM github_replaced WHERE run_id=$1)
         ON CONFLICT (run_id) DO UPDATE SET texts=excluded.texts",
    )
    .bind(run)
    .bind(sqlx::types::Json(&found))
    .execute(db)
    .await?;
    Ok(())
}

/// What the host replaced in a run's work, its units' included: each detail
/// once for every place.
async fn replaced(db: &PgPool, run: Uuid) -> sqlx::Result<Vec<Finding>> {
    type Lists = (
        sqlx::types::Json<Vec<Finding>>,
        sqlx::types::Json<Vec<Finding>>,
    );
    let lists: Vec<Lists> = sqlx::query_as(
        "SELECT x.files,x.texts FROM github_replaced x JOIN runs r ON r.id=x.run_id
         WHERE r.id=$1 OR r.sprint_run=$1 ORDER BY r.created_at,r.id",
    )
    .bind(run)
    .fetch_all(db)
    .await?;
    let mut seen = HashSet::new();
    let (files, texts): (Vec<_>, Vec<_>) = lists.into_iter().map(|(f, t)| (f.0, t.0)).unzip();
    Ok(files
        .into_iter()
        .chain(texts)
        .flatten()
        .filter(|f| seen.insert((f.place.clone(), f.digest.clone())))
        .collect())
}

/// For the run's own page, or null.
pub(super) async fn shown(db: &PgPool, login: &str, run: Uuid) -> sqlx::Result<Value> {
    let found = replaced(db, run).await?;
    if found.is_empty() {
        return Ok(Value::Null);
    }
    let Some((repository, admin)) = bound(db, login, run).await? else {
        return Ok(Value::Null);
    };
    let digests: Vec<&str> = found.iter().filter_map(|f| f.digest.as_deref()).collect();
    let allowed: HashSet<String> = sqlx::query_scalar(
        "SELECT digest FROM github_allowed WHERE repository=lower($1) AND digest=ANY($2)",
    )
    .bind(&repository)
    .bind(digests)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();
    let findings: Vec<Value> = found
        .iter()
        .map(|f| {
            let open = f.digest.as_ref().is_some_and(|d| !allowed.contains(d));
            json!({
                "place": f.place, "line": f.line, "kind": f.kind, "stand_in": f.stand_in,
                "key": key(f).filter(|_| open),
            })
        })
        .collect();
    Ok(json!({
        "run_id": run, "repository": repository, "findings": findings, "can_allow": admin,
    }))
}

/// The repository a run sends to, for a member, and whether they are an admin.
async fn bound(db: &PgPool, login: &str, run: Uuid) -> sqlx::Result<Option<(String, bool)>> {
    sqlx::query_as(
        "SELECT g.repository,m.role='admin' FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN github_projects g ON g.project_id=c.project_id AND g.repository<>''
         JOIN members m ON m.project_id=c.project_id AND m.login=$2
         WHERE r.id=$1 AND (m.role='admin' OR c.owner_login=$2)",
    )
    .bind(run)
    .bind(login)
    .fetch_optional(db)
    .await
}

/// From now on this detail is sent as it is. What was replaced stays so.
async fn allow_replaced(app: &App, login: &str, run: Uuid, choice: &str) -> Api {
    let (repository, admin) = bound(&app.db, login, run).await?.ok_or_else(missing)?;
    let found = replaced(&app.db, run).await?;
    let chosen = found.iter().find(|f| key(f) == Some(choice));
    let Some((digest, kind)) = chosen.and_then(|f| Some((f.digest.as_ref()?, f.kind.as_ref()?)))
    else {
        return Err(missing());
    };
    if !admin {
        return Err(conflict("Ask a project admin to allow this."));
    }
    remember(&app.db, &repository, digest, kind, login).await?;
    app.changed_in(changes::What::of(run).on(About::Github));
    Ok(Json(json!({"replaced": shown(&app.db, login, run).await?})))
}

/// Allow one value in one repository.
pub(crate) async fn remember<'e>(
    db: impl sqlx::PgExecutor<'e>,
    repository: &str,
    digest: &str,
    kind: &str,
    login: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO github_allowed(repository,digest,kind,allowed_by) VALUES ($1,$2,$3,$4)
         ON CONFLICT DO NOTHING",
    )
    .bind(repository.to_ascii_lowercase())
    .bind(digest)
    .bind(kind)
    .bind(login)
    .execute(db)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Refusals that wait for a person.

pub(super) async fn store(
    db: &PgPool,
    run: Uuid,
    project: Uuid,
    repository: &str,
    findings: &[Finding],
) -> sqlx::Result<()> {
    let shown = &findings[..findings.len().min(LISTED)];
    sqlx::query(
        "INSERT INTO github_refusals(run_id,project_id,repository,findings) VALUES ($1,$2,$3,$4)
         ON CONFLICT (run_id) DO UPDATE SET repository=$3,findings=$4,created_at=now()",
    )
    .bind(run)
    .bind(project)
    .bind(repository)
    .bind(sqlx::types::Json(shown))
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn clear(db: &PgPool, run: Uuid) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM github_refusals WHERE run_id=$1")
        .bind(run)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Refusal {
    id: Uuid,
    run_id: Uuid,
    project_id: Uuid,
    project_name: String,
    conversation_id: Uuid,
    repository: String,
    findings: sqlx::types::Json<Vec<Finding>>,
    since: i64,
    admin: bool,
    mine: bool,
    /// Why DEV left private details in, its units' included.
    answers: sqlx::types::Json<Vec<Answer>>,
}

/// The short handle Allow takes: enough to tell the findings of one refusal
/// apart.
pub(crate) fn key(finding: &Finding) -> Option<&str> {
    finding.digest.as_deref().map(|d| &d[..16])
}

impl Refusal {
    /// What a person sees. A vault entry's name goes to its owner only, as
    /// everywhere else.
    fn view(&self, login: &str) -> Value {
        let findings: Vec<Value> = self
            .findings
            .iter()
            .map(|f| {
                json!({
                    "place": f.place, "line": f.line, "commit": f.commit, "kind": f.kind,
                    "name": f.name.as_ref().filter(|_| f.holder.as_deref().unwrap_or(LOCAL) == login), "key": key(f),
                    "stand_in": f.stand_in,
                })
            })
            .collect();
        // Only what is said about something that is still held.
        let held = |a: &&Answer| {
            let mut digests = a.findings.iter().map(|f| &f.digest);
            digests.any(|d| self.findings.iter().any(|f| f.digest == *d)) && !a.reason.is_empty()
        };
        let reasons: Vec<&str> = self
            .answers
            .iter()
            .filter(held)
            .map(|a| a.reason.as_str())
            .collect();
        json!({
            "reason": (!reasons.is_empty()).then(|| reasons.join("\n\n")),
            "id": self.id, "run_id": self.run_id, "project_id": self.project_id,
            "project_name": self.project_name, "conversation_id": self.conversation_id,
            "repository": self.repository, "since": self.since, "findings": findings,
            "can_allow": self.admin, "can_repair": self.mine,
        })
    }
}

/// Refusals this person may see: a project admin's, and those of their own
/// chats. Later work in the same chat replaces one.
async fn visible(db: &PgPool, login: &str, run: Option<Uuid>) -> sqlx::Result<Vec<Refusal>> {
    sqlx::query_as(
        "SELECT x.id,x.run_id,x.project_id,p.name AS project_name,c.id AS conversation_id,
                x.repository,x.findings,floor(extract(epoch FROM x.created_at))::bigint AS since,
                m.role='admin' AS admin,c.owner_login=$1 AS mine,
                coalesce((SELECT jsonb_path_query_array(jsonb_agg(y.answers ORDER BY u.created_at,u.id),'$[*][*]')
                    FROM github_replaced y JOIN runs u ON u.id=y.run_id
                    WHERE u.id=x.run_id OR u.sprint_run=x.run_id),'[]') AS answers
         FROM github_refusals x JOIN projects p ON p.id=x.project_id
         JOIN runs r ON r.id=x.run_id JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=x.project_id AND m.login=$1
         WHERE (m.role='admin' OR c.owner_login=$1)
           AND CASE WHEN $2::uuid IS NULL THEN x.id::text IN (SELECT source FROM waiting_you
                WHERE login=$1 AND kind='refusal') ELSE x.run_id=$2 END
         ORDER BY x.created_at DESC LIMIT 100",
    )
    .bind(login)
    .bind(run)
    .fetch_all(db)
    .await
}

/// For Check in.
pub(crate) async fn waiting_on(db: &PgPool, login: &str) -> sqlx::Result<Vec<Value>> {
    let rows = visible(db, login, None).await?;
    Ok(rows.iter().map(|r| r.view(login)).collect())
}

/// For the run's own page, or null.
pub(super) async fn view(db: &PgPool, login: &str, run: Uuid) -> sqlx::Result<Value> {
    let rows = visible(db, login, Some(run)).await?;
    Ok(rows.first().map_or(Value::Null, |r| r.view(login)))
}

async fn one(app: &App, login: &str, run: Uuid) -> Api<Refusal> {
    visible(&app.db, login, Some(run))
        .await?
        .into_iter()
        .next()
        .ok_or_else(missing)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Allow {
    key: String,
}

/// Allow one value in this repository, then send once nothing else is
/// refused. For a project admin only, and never for what the vault holds. A
/// private detail the host replaced can be allowed for the next time.
/// `Operator` is a signed-in person: an agent has no way to be one,
/// whatever its command access.
pub(super) async fn allow(
    State(app): State<App>,
    Extension(operator): Extension<Operator>,
    Path(run): Path<Uuid>,
    Json(choice): Json<Allow>,
) -> Api {
    let login = operator.0.clone();
    let waiting = visible(&app.db, &login, Some(run))
        .await?
        .into_iter()
        .next();
    let Some(refusal) = waiting else {
        return allow_replaced(&app, &login, run, &choice.key).await;
    };
    if !refusal.admin {
        return Err(conflict("Ask a project admin to allow this."));
    }
    let Some(chosen) = refusal
        .findings
        .iter()
        .find(|f| key(f) == Some(choice.key.as_str()))
        .cloned()
    else {
        // It can also be one the host replaced in the same work.
        let found = replaced(&app.db, run).await?;
        if found.iter().any(|f| key(f) == Some(choice.key.as_str())) {
            return allow_replaced(&app, &login, run, &choice.key).await;
        }
        return Err(conflict("This refusal changed. Check it again."));
    };
    let (Some(digest), Some(kind)) = (chosen.digest, chosen.kind) else {
        return Err(missing());
    };
    let left: Vec<&Finding> = refusal
        .findings
        .iter()
        .filter(|f| f.digest.as_ref() != Some(&digest))
        .collect();
    let mut tx = app.db.begin().await?;
    // Exactly the refusal that was read, by someone who is still an admin.
    let same = sqlx::query_scalar::<_, Uuid>(
        "SELECT x.id FROM github_refusals x JOIN members m ON m.project_id=x.project_id
         WHERE x.id=$1 AND x.findings=$2 AND m.login=$3 AND m.role='admin' FOR UPDATE OF x",
    )
    .bind(refusal.id)
    .bind(&refusal.findings)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?;
    if same.is_none() {
        return Err(conflict("This refusal changed. Check it again."));
    }
    remember(&mut *tx, &refusal.repository, &digest, &kind, &login).await?;
    if left.is_empty() {
        sqlx::query("DELETE FROM github_refusals WHERE id=$1")
            .bind(refusal.id)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query("UPDATE github_refusals SET findings=$2 WHERE id=$1")
            .bind(refusal.id)
            .bind(sqlx::types::Json(&left))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    app.changed_in(changes::What::of(run).on(About::Github));
    if left.is_empty() {
        sqlx::query(
            "UPDATE runs SET status='running',finished_at=NULL,progress='Opening the pull request'
             WHERE id=$1 AND conducted AND status='blocked' AND NOT cancel_requested
               AND delivery->>'stage'='merging' AND review_fingerprint IS NOT NULL",
        )
        .bind(run)
        .execute(&app.db)
        .await?;
        super::draft::again(&app.db, run).await?;
    }
    // Work still in review goes on: its draft follows by itself.
    let ended = sqlx::query_scalar::<_, bool>(
        "SELECT status NOT IN ('queued','running') FROM runs WHERE id=$1",
    )
    .bind(run)
    .fetch_one(&app.db)
    .await?;
    if left.is_empty() && refusal.mine && ended {
        // On its own task: closing the page does not stop the send half way.
        let send = super::open::open(State(app), Extension(operator), Path(run));
        return tokio::spawn(send).await.unwrap_or_else(|_| {
            Err(conflict(
                "Allowed, but not sent. Open the pull request again.",
            ))
        });
    }
    Ok(Json(json!({"refused": view(&app.db, &login, run).await?})))
}

/// Hand the refusal back to the agent: a reviewed follow-up in the same chat,
/// on the same lead and reviewer.
pub(super) async fn repair(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    let refusal = one(&app, &login, run).await?;
    let mut tx = app.db.begin().await?;
    let found = sqlx::query_as::<_, (Uuid, Uuid, Option<String>, Option<Value>, bool)>(
        "SELECT c.project_id,c.id,r.workload,r.delivery->'reviewer',
            coalesce(r.conducted AND r.status='blocked' AND r.delivery->>'stage'='merging',false)
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN github_refusals x ON x.run_id=r.id
         WHERE r.id=$1 AND c.owner_login=$2 AND r.status NOT IN ('queued','running')
           AND NOT EXISTS(SELECT FROM runs l WHERE l.conversation_id=c.id AND l.created_at>r.created_at)
         FOR UPDATE OF r",
    )
    .bind(run)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((project, conversation, workload, reviewer, resume)) = found else {
        return Err(conflict(
            "This chat is at work or moved on. Ask for the repair there.",
        ));
    };
    if resume {
        crate::delivery::manage::go_on(&mut tx, run).await?;
        tx.commit().await?;
        app.changed_in(changes::What::of(run).on(changes::About::Github));
        crate::scheduler::wake();
        return Ok(Json(json!({"id": run, "conversation_id": conversation})));
    }
    let reviewer = reviewer.and_then(|v| serde_json::from_value(v).ok());
    let turn = crate::api::Turn::follow_up(
        conversation,
        "build".into(),
        receipt(&refusal.findings),
        crate::models::Selection::continuing(workload.unwrap_or_else(|| "medium".into()), run),
    )
    .reviewed(crate::models::Selection::medium(reviewer));
    let queued = crate::api::enqueue(&app, &mut tx, project, &login, turn, Uuid::new_v4()).await?;
    sqlx::query("DELETE FROM github_refusals WHERE run_id=$1")
        .bind(run)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.changed_in(changes::What::of(run).on(changes::About::Github));
    Ok(queued)
}

/// Take it off Check in. Nothing is allowed or sent.
pub(super) async fn set_aside(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    one(&app, &login, run).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM github_refusals WHERE run_id=$1")
        .bind(run)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM draft_pulls WHERE run_id=$1 AND note IS NOT NULL AND next_at IS NULL")
        .bind(run)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    app.changed_in(changes::What::of(run).on(About::Github));
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Reading patches.

struct Hunk {
    /// One column per parent.
    columns: usize,
    parents: Vec<usize>,
    result: usize,
    line: usize,
}

/// What the current line is, for the pieces that follow of a very long one.
#[derive(Clone, Copy, PartialEq)]
enum Class {
    Skip,
    Message,
    Context,
    Added,
}

/// Place, line, commit, vault entry and digest: one finding is listed once.
type Seen = (
    String,
    Option<usize>,
    Option<String>,
    Option<Uuid>,
    Option<String>,
);

/// Reads `git log -p` or `git diff` output as it arrives. The hunk header's
/// own counts say where file content ends, so no content can pass for a
/// header, a commit or the end.
pub(crate) struct Scan<'a> {
    checker: &'a Checker,
    taker: Option<&'a mut dyn Taker>,
    pub(super) findings: Vec<Finding>,
    seen: HashSet<Seen>,
    commit: Option<String>,
    place: String,
    /// Commit time for ordering the model's material.
    time: i64,
    /// The file's path with marks, and its Git ID, for the taker.
    shown: Option<String>,
    blob: Option<String>,
    /// A new file whose name has not been checked yet: its first header line.
    unnamed: Option<String>,
    header: String,
    hunk: Option<Hunk>,
    message: bool,
    class: Class,
    text: String,
    /// `text` goes on from earlier text of the same place.
    cut: bool,
    /// The start range already considered for the audit's value list.
    value_from: usize,
    /// Byte offset, line number, and whether the line is added.
    lines: Vec<(usize, usize, bool)>,
    names: StandIns,
}

impl<'a> Scan<'a> {
    pub(super) fn new(checker: &'a Checker) -> Self {
        Self {
            checker,
            taker: None,
            findings: Vec::new(),
            seen: HashSet::new(),
            commit: None,
            place: String::new(),
            time: 0,
            shown: None,
            blob: None,
            unnamed: None,
            header: String::new(),
            hunk: None,
            message: false,
            class: Class::Skip,
            text: String::new(),
            cut: false,
            value_from: 0,
            lines: Vec::new(),
            names: StandIns::default(),
        }
    }

    /// A scan that hands on all it finds and the text it read.
    pub(crate) fn taking(checker: &'a Checker, taker: &'a mut dyn Taker) -> Self {
        Self {
            taker: Some(taker),
            ..Self::new(checker)
        }
    }

    pub(crate) async fn read(&mut self, input: impl AsyncRead + Unpin) -> Result<()> {
        let mut input = BufReader::with_capacity(256 << 10, input);
        let mut piece = Vec::new();
        let mut start = true;
        loop {
            piece.clear();
            // A line can be a whole minified file: take it in pieces.
            let n = (&mut input)
                .take(1 << 20)
                .read_until(b'\n', &mut piece)
                .await?;
            if n == 0 {
                break;
            }
            let end = piece.last() == Some(&b'\n');
            if start {
                self.line(&piece)?;
            } else {
                self.push(&piece);
            }
            start = end;
            if self.text.len() >= WINDOW {
                self.check(false);
                tokio::task::yield_now().await;
            }
        }
        ensure!(
            self.hunk.is_none() && !self.message,
            "The changes ended early"
        );
        self.close();
        Ok(())
    }

    fn line(&mut self, line: &[u8]) -> Result<()> {
        if self.message {
            return self.message_line(line);
        }
        if let Some(hunk) = &mut self.hunk {
            if line.starts_with(b"\\") {
                self.class = Class::Skip;
                return Ok(());
            }
            // An empty context line may have lost its columns.
            let columns = line.get(..hunk.columns).unwrap_or(b"");
            let gone = columns.contains(&b'-');
            for (left, mark) in hunk.parents.iter_mut().zip(columns) {
                if *mark == if gone { b'-' } else { b' ' } {
                    *left = left.checked_sub(1).context("Unexpected patch")?;
                }
            }
            ensure!(
                columns.len() == hunk.columns
                    && columns.iter().all(|c| matches!(c, b' ' | b'+' | b'-')),
                "Unexpected patch"
            );
            let number = hunk.line;
            if !gone {
                hunk.result = hunk.result.checked_sub(1).context("Unexpected patch")?;
                hunk.line += 1;
            }
            let last = hunk.result == 0 && hunk.parents.iter().all(|n| *n == 0);
            let body = &line[hunk.columns..];
            self.class = if gone {
                Class::Skip
            } else if columns.iter().all(|c| *c == b'+') {
                Class::Added
            } else {
                Class::Context
            };
            if !gone {
                self.lines
                    .push((self.text.len(), number, self.class == Class::Added));
            }
            self.push(body);
            if last {
                self.hunk = None;
            }
            return Ok(());
        }
        self.class = Class::Skip;
        if line.first() == Some(&0) {
            self.close();
            self.message = true;
            return self.commit_header(line);
        }
        if line.starts_with(b"diff --") {
            self.close();
            self.header = trimmed(line);
            self.place.clear();
            self.shown = None;
            self.blob = None;
        } else if let Some(ids) = after(line, &["index "]) {
            // `a..b mode`, or `a,b..c` in a merge.
            let after = ids.split_once("..").map(|(_, to)| to);
            self.blob = after.and_then(|to| to.split(' ').next()).map(Into::into);
        } else if line.starts_with(b"new file mode ") {
            self.unnamed = Some(self.header.clone());
        } else if let Some(name) = after(line, &["rename to ", "copy to "]) {
            self.path(&name, true);
        } else if let Some(name) = after(line, &["+++ "]) {
            if name != "/dev/null" {
                let new = self.unnamed.take().is_some();
                self.path(name.strip_prefix("b/").unwrap_or(&name), new);
            }
        } else if line.starts_with(b"@@") {
            self.check(true);
            self.hunk = Some(hunk(line)?);
        }
        Ok(())
    }

    /// `\0<id>\0<author>\0<committer>\0<message…>\0`, the message on as many
    /// lines as it has. Git allows no NUL inside any of them.
    fn commit_header(&mut self, line: &[u8]) -> Result<()> {
        let mut parts = line[1..].splitn(if self.taker.is_some() { 5 } else { 4 }, |b| *b == 0);
        let id = parts.next().map(trimmed).context("Unexpected patch")?;
        ensure!(
            matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Unexpected patch"
        );
        self.commit = Some(id);
        if self.taker.is_some() {
            self.time = parts
                .next()
                .map(trimmed)
                .and_then(|at| at.parse().ok())
                .context("Unexpected commit time")?;
        }
        for place in ["commit author", "committer"] {
            let who = parts.next().map(trimmed).context("Unexpected patch")?;
            self.whole(place, &who);
            if let Some(taker) = &mut self.taker {
                let text = self.checker.hide(&who, "", taker.marks());
                let values = self.checker.audit_values(
                    &who,
                    place,
                    &[(0, 1, true)],
                    0..who.len(),
                    taker.marks(),
                    None,
                );
                taker.candidates(
                    CandidatePlace {
                        place,
                        commit: self.commit.as_deref(),
                        blob: None,
                        file: false,
                    },
                    values,
                );
                taker.piece(Piece {
                    commit: self.commit.clone().unwrap_or_default(),
                    time: self.time,
                    place: place.to_owned(),
                    file: false,
                    blob: None,
                    lines: Some(vec![(1, true, text)]),
                });
            }
        }
        self.place = "commit message".into();
        self.shown = None;
        self.blob = None;
        let rest = parts.next().context("Unexpected patch")?.to_vec();
        self.message_line(&rest)
    }

    fn message_line(&mut self, line: &[u8]) -> Result<()> {
        let number = self.lines.last().map_or(1, |(_, n, _)| n + 1);
        self.lines.push((self.text.len(), number, true));
        self.class = Class::Message;
        self.push(line);
        Ok(())
    }

    fn push(&mut self, mut bytes: &[u8]) {
        if self.class == Class::Skip {
            return;
        }
        let ended = self.class == Class::Message && bytes.contains(&0);
        if ended {
            bytes = bytes.split(|b| *b == 0).next().unwrap_or_default();
        }
        self.text.push_str(&String::from_utf8_lossy(bytes));
        if ended {
            self.check(true);
            self.message = false;
            self.class = Class::Skip;
        }
    }

    /// The file the next lines belong to. A new name is content too.
    fn path(&mut self, name: &str, new: bool) {
        let name = name.trim_end_matches('\t');
        let name = name
            .strip_prefix('"')
            .and_then(|n| n.strip_suffix('"'))
            .unwrap_or(name);
        // A name that holds a value is never repeated, whoever added it.
        let held = self.checker.matches(name, "");
        if let Some(taker) = &mut self.taker {
            let shown = if name.contains(['\0', '\r']) {
                self.checker.hide(name, "", taker.marks())
            } else {
                cover(name, 0..name.len(), &taker.marks().hits(&held), FAKE)
            };
            self.shown = Some(shown);
        }
        if new {
            if let Some(taker) = &mut self.taker {
                let values = self.checker.audit_values(
                    name,
                    "",
                    &[(0, 1, true)],
                    0..name.len(),
                    taker.marks(),
                    None,
                );
                taker.candidates(
                    CandidatePlace {
                        place: self.shown.as_deref().unwrap_or(name),
                        commit: self.commit.as_deref(),
                        blob: self.blob.as_deref(),
                        file: true,
                    },
                    values,
                );
            }
            self.whole("a file name", name);
        }
        self.place = if held.is_empty() {
            name.to_owned()
        } else if held.iter().all(|m| matches!(m.what, What::Detail(..))) {
            "a file with a private detail in its name".into()
        } else {
            "a file with a secret in its name".into()
        };
    }

    fn whole(&mut self, place: &str, text: &str) {
        for found in self.checker.matches_as(text, "", &mut self.names) {
            self.add(place.to_owned(), None, &found);
        }
    }

    fn close(&mut self) {
        self.check(true);
        if let Some(header) = self.unnamed.take() {
            // A new file without text: only its header names it.
            self.whole("a file name", &header);
        }
    }

    /// Check the text gathered so far. Unless it is `done`, its tail stays
    /// to be read again with what follows.
    fn check(&mut self, done: bool) {
        if self.text.is_empty() {
            self.lines.clear();
            self.cut = false;
            self.value_from = 0;
            return;
        }
        let checker = self.checker;
        let (mut found, details) = if self.taker.is_some() {
            checker.value_scan(&self.text, &self.place, &mut self.names)
        } else {
            (
                checker.everywhere(&self.text, &self.place, &mut self.names),
                Vec::new(),
            )
        };
        // At a cut, half of a longer name or address can look like a whole
        // one. It is whole in the text before or after this.
        let (start, end) = (self.cut, (!done).then_some(self.text.len()));
        found.retain(|m| {
            !matches!(m.what, What::Detail(..))
                || !(start && m.range.start == 0 || end == Some(m.range.end))
        });
        if let Some(taker) = &mut self.taker {
            let to = if done {
                self.text.len()
            } else {
                self.text
                    .floor_char_boundary(self.text.len().saturating_sub(OVERLAP / 2))
            };
            // The kept overlap includes any complete line that crossed a cut.
            let mut lines = self.text.as_str();
            if self.cut {
                lines = lines.split_once('\n').map_or("", |(_, rest)| rest);
            }
            if !done && !lines.ends_with('\n') {
                lines = lines.rsplit_once('\n').map_or("", |(whole, _)| whole);
            }
            taker.repository_lines(lines);
            let values = candidates(
                &self.text,
                details,
                &self.lines,
                self.value_from..to,
                &found,
                taker.marks(),
                None,
            );
            taker.candidates(
                CandidatePlace {
                    place: self.shown.as_deref().unwrap_or(&self.place),
                    commit: self.commit.as_deref(),
                    blob: self.blob.as_deref(),
                    file: self.shown.is_some(),
                },
                values,
            );
            self.value_from = to;
        }
        self.hand(&found, done);
        for hit in found {
            let first = self
                .lines
                .partition_point(|(at, ..)| *at <= hit.range.start)
                .saturating_sub(1);
            // Only what is added counts, not the unchanged lines around it.
            let line = self.lines[first..]
                .iter()
                .take_while(|(at, ..)| *at < hit.range.end)
                .find(|(.., added)| *added)
                .map(|(_, line, _)| *line);
            if let Some(line) = line {
                self.add(self.place.clone(), Some(line), &hit);
            }
        }
        if done {
            self.text.clear();
            self.lines.clear();
            self.cut = false;
            self.value_from = 0;
            return;
        }
        self.cut = true;
        let cut = self
            .text
            .floor_char_boundary(self.text.len().saturating_sub(OVERLAP));
        let first = self
            .lines
            .partition_point(|(at, ..)| *at <= cut)
            .saturating_sub(1);
        self.value_from = self.value_from.saturating_sub(cut);
        self.text.drain(..cut);
        self.lines.drain(..first);
        for (at, ..) in &mut self.lines {
            *at = at.saturating_sub(cut);
        }
    }

    /// Give the text just checked to the taker, line by line, with marks.
    fn hand(&mut self, found: &[Match], done: bool) {
        let Some(taker) = &mut self.taker else {
            return;
        };
        if !done && self.cut || self.text.is_empty() {
            return;
        }
        // One that came in pieces is handed on as too large, once.
        let whole = done && !self.cut;
        if done && self.cut {
            return;
        }
        let lines = whole.then(|| {
            let hits = taker.marks().hits(found);
            let mut first = 0;
            let ends = self.lines.iter().skip(1).map(|(at, ..)| *at);
            let ends = ends.chain([self.text.len()]);
            (self.lines.iter().zip(ends))
                .map(|((at, number, added), end)| {
                    while hits.get(first).is_some_and(|(range, _)| range.end <= *at) {
                        first += 1;
                    }
                    let remaining = &hits[first..];
                    let last = remaining.partition_point(|(range, _)| range.start < end);
                    let line = cover(&self.text, *at..end, &remaining[..last], FAKE);
                    let line = line.trim_end_matches(['\n', '\r']).to_owned();
                    (*number, *added, line)
                })
                .collect()
        });
        taker.piece(Piece {
            commit: self.commit.clone().unwrap_or_default(),
            time: self.time,
            place: self.shown.clone().unwrap_or_else(|| self.place.clone()),
            file: self.shown.is_some(),
            blob: self.blob.clone(),
            lines,
        });
    }

    fn add(&mut self, place: String, line: Option<usize>, found: &Match) {
        let commit = self.commit.clone();
        let finding = finding(place, line, commit, found);
        let key = (
            finding.place.clone(),
            finding.line,
            finding.commit.clone(),
            finding.entry,
            finding.digest.clone(),
        );
        if let Some(taker) = &mut self.taker {
            if self.seen.insert(key) {
                taker.finding(finding);
            }
        } else if self.findings.len() < 1000 && self.seen.insert(key) {
            self.findings.push(finding);
        }
    }
}

fn trimmed(line: &[u8]) -> String {
    String::from_utf8_lossy(line)
        .trim_end_matches(['\n', '\r'])
        .to_owned()
}

fn after(line: &[u8], prefixes: &[&str]) -> Option<String> {
    prefixes
        .iter()
        .find_map(|p| line.strip_prefix(p.as_bytes()))
        .map(trimmed)
}

/// Where each `dropped`, a character of one byte, was in the text without them.
fn gone(text: &str, dropped: char) -> Vec<usize> {
    text.match_indices(dropped)
        .enumerate()
        .map(|(before, (at, _))| at - before)
        .collect()
}

/// The place in the whole text of a range found in the text without them.
fn original(gone: &[usize], range: &Range<usize>) -> Range<usize> {
    let at = |place: usize| place + gone.partition_point(|g| *g <= place);
    at(range.start)..at(range.end)
}

/// `@@ -a,b +c,d @@`, or with one more `@` and `-a,b` for each further parent.
fn hunk(line: &[u8]) -> Result<Hunk> {
    let text = String::from_utf8_lossy(line);
    let marks = text.bytes().take_while(|b| *b == b'@').count();
    let mut words = text[marks..].split_ascii_whitespace();
    let mut range = |sign: char| -> Result<(usize, usize)> {
        let word = words
            .next()
            .and_then(|w| w.strip_prefix(sign))
            .context("Unexpected patch")?;
        let (at, count) = word.split_once(',').unwrap_or((word, "1"));
        Ok((at.parse()?, count.parse()?))
    };
    let columns = marks - 1;
    let parents = (0..columns)
        .map(|_| range('-').map(|r| r.1))
        .collect::<Result<Vec<_>>>()?;
    let (line, result) = range('+')?;
    ensure!(
        result > 0 || parents.iter().any(|n| *n > 0),
        "Unexpected patch"
    );
    Ok(Hunk {
        columns,
        parents,
        result,
        line,
    })
}

#[cfg(test)]
mod tests;
