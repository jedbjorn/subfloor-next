//! The secret check on everything the host sends to GitHub, made on exactly
//! what is sent, just before it is sent: the commits of a push (each unsent
//! one, with its messages and file names, not only the final tree) and every
//! text of an API write.
//!
//! A value from the vault is always refused. A real key the vault does not
//! know (its issuer's exact format, `vault::detect::boundary`) is refused
//! until a person allows that value in that repository. Placeholders and
//! values that are public by design pass. Content GitHub already has is not
//! read again. Nothing here keeps, logs or returns a value: a finding is a
//! place, a kind and, for an unknown key, a keyed digest.
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    conflict, missing,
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
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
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

/// One value found in what would be sent. Never the value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Finding {
    /// A file, or what else holds it, such as "commit message".
    pub place: String,
    pub line: Option<usize>,
    /// The unsent commit that adds it, when the final files do not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// What kind of key it looks like. None for a vault value.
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
    /// What Allow stores, for an unknown key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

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
            (Some(kind), _) => format!("looks like a real {kind}"),
            (None, Some(name)) if names => format!("the vault value \"{name}\""),
            _ => "a vault value".into(),
        }
    }
}

/// One line for an error or a log: how many, never what.
pub(crate) fn refused(findings: &[Finding]) -> String {
    match findings {
        [one] => format!("Not sent to GitHub. {}.", one.line(false)),
        many => format!("Not sent to GitHub. {} secrets found.", many.len()),
    }
}

/// How a receipt starts. A pull request for a repair keeps the title and
/// summary of the work it repairs (`open::approved`).
pub(super) const RECEIPT: &str = "GitHub check:";

/// What the agent is told: where, what kind, and the repair.
pub(crate) fn receipt(findings: &[Finding]) -> String {
    let mut out = format!("{RECEIPT} not sent, it holds secrets.\n");
    for finding in findings.iter().take(LISTED) {
        out += &format!("- {}\n", finding.line(true));
    }
    out += "Take each value out, other copies too, and read it from the environment or the vault. Never print a value.\n";
    if findings.iter().any(|f| f.commit.is_some()) {
        out += "A value in an unsent commit also has to leave that commit.\n";
    }
    if findings.iter().any(|f| f.kind.is_some()) {
        out +=
            "If one is not a real key, leave it and say why. A person can allow it. You cannot.\n";
    }
    out
}

/// The check for one repository, with the vault values and allowed digests
/// it needs. Loaded just before each use.
pub(crate) struct Checker {
    needles: Arc<Needles>,
    allowed: HashSet<String>,
    repository: String,
}

struct Match {
    kind: Kind,
    range: Range<usize>,
    digest: Option<String>,
}

impl Checker {
    /// Fails with one line for the person when the vault is locked or cannot
    /// be read: what it holds is then unknown, so nothing may be sent.
    pub(crate) async fn load(db: &PgPool, repository: &str) -> Result<Self, String> {
        let needles = crate::vault::scrub::complete()
            .await
            .map_err(|reason| format!("{reason} Nothing goes to GitHub until then."))?;
        let allowed = sqlx::query_scalar("SELECT digest FROM github_allowed WHERE repository=$1")
            .bind(repository.to_ascii_lowercase())
            .fetch_all(db)
            .await
            .map_err(|_| "Couldn't run the secret check. Nothing was sent.")?;
        Ok(Self {
            needles,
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
            allowed: HashSet::new(),
            repository: "example/calculator".into(),
        }
    }

    fn matches(&self, text: &str, path: &str) -> Vec<Match> {
        detect::boundary(&self.needles, text, path)
            .into_iter()
            .filter_map(|(kind, range)| {
                let digest = matches!(kind, Kind::Shape(_))
                    .then(|| detect::allow_digest(&self.repository, &text[range.clone()]));
                if digest.as_ref().is_some_and(|d| self.allowed.contains(d)) {
                    return None;
                }
                Some(Match {
                    kind,
                    range,
                    digest,
                })
            })
            .collect()
    }

    /// Text the host composes from an agent's words, with every value taken
    /// out: a pull request then opens instead of stopping on its own summary.
    pub(crate) fn redact(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut done = 0;
        for found in self.matches(text, "") {
            if found.range.start >= done {
                out.push_str(&text[done..found.range.start]);
                out.push_str(REDACTED);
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

    /// Findings in what a patch adds.
    pub(crate) async fn patch(&self, patch: &str) -> Result<Vec<Finding>> {
        let mut scan = Scan::new(self);
        scan.read(patch.as_bytes()).await?;
        Ok(scan.findings)
    }
}

fn finding(place: String, line: Option<usize>, commit: Option<String>, found: &Match) -> Finding {
    let (kind, entry) = match found.kind {
        Kind::Shape(kind) => (Some(kind.to_owned()), None),
        Kind::Vault { entry, .. } => (None, Some(entry)),
    };
    Finding {
        place,
        line,
        commit,
        kind,
        entry,
        name: None,
        holder: None,
        digest: found.digest.clone(),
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

/// Findings in what a reviewed run changed so far, when its project sends to
/// GitHub. The push makes the binding check later; when this one cannot run,
/// it finds nothing.
pub(crate) async fn preflight(db: &PgPool, run: Uuid, patch: &str) -> Vec<Finding> {
    let found = async {
        let repository: Option<String> = sqlx::query_scalar(
            "SELECT g.repository FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN github_projects g ON g.project_id=c.project_id
             WHERE r.id=$1 AND g.repository<>''",
        )
        .bind(run)
        .fetch_optional(db)
        .await?;
        let Some(repository) = repository else {
            return Ok(Vec::new());
        };
        let checker = Checker::load(db, &repository)
            .await
            .map_err(anyhow::Error::msg)?;
        let mut findings = checker.patch(patch).await?;
        name(db, run, &mut findings).await?;
        Ok::<_, anyhow::Error>(findings)
    };
    found.await.unwrap_or_else(|e| {
        eprintln!("The early secret check did not run: {e}");
        Vec::new()
    })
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
}

/// The short handle Allow takes: enough to tell the findings of one refusal
/// apart.
fn key(finding: &Finding) -> Option<&str> {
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
                })
            })
            .collect();
        json!({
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
                m.role='admin' AS admin,c.owner_login=$1 AS mine
         FROM github_refusals x JOIN projects p ON p.id=x.project_id
         JOIN runs r ON r.id=x.run_id JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=x.project_id AND m.login=$1
         WHERE (m.role='admin' OR c.owner_login=$1)
           AND CASE WHEN $2::uuid IS NULL THEN NOT EXISTS(SELECT FROM runs l
                WHERE l.conversation_id=c.id AND l.kind<>'ask' AND l.created_at>r.created_at)
               ELSE x.run_id=$2 END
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
/// refused. For a project admin only, and only for a key the vault does not
/// hold. `Operator` is a signed-in person: an agent has no way to be one,
/// whatever its command access.
pub(super) async fn allow(
    State(app): State<App>,
    Extension(operator): Extension<Operator>,
    Path(run): Path<Uuid>,
    Json(choice): Json<Allow>,
) -> Api {
    let login = operator.0.clone();
    let refusal = one(&app, &login, run).await?;
    if !refusal.admin {
        return Err(conflict("Ask a project admin to allow this."));
    }
    let Some(chosen) = refusal
        .findings
        .iter()
        .find(|f| key(f) == Some(choice.key.as_str()))
        .cloned()
    else {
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
    sqlx::query(
        "INSERT INTO github_allowed(repository,digest,kind,allowed_by) VALUES ($1,$2,$3,$4)
         ON CONFLICT DO NOTHING",
    )
    .bind(refusal.repository.to_ascii_lowercase())
    .bind(&digest)
    .bind(&kind)
    .bind(&login)
    .execute(&mut *tx)
    .await?;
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
    app.changed();
    if left.is_empty() {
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
    let found = sqlx::query_as::<_, (Uuid, Uuid, Option<String>, Option<Value>)>(
        "SELECT c.project_id,c.id,r.workload,r.delivery->'reviewer'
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
    let Some((project, conversation, workload, reviewer)) = found else {
        return Err(conflict(
            "This chat is at work or moved on. Ask for the repair there.",
        ));
    };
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
    app.changed();
    app.private_changed(&login);
    Ok(queued)
}

/// Take it off Check in. Nothing is allowed or sent.
pub(super) async fn set_aside(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(run): Path<Uuid>,
) -> Api {
    one(&app, &login, run).await?;
    clear(&app.db, run).await?;
    app.changed();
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
pub(super) struct Scan<'a> {
    checker: &'a Checker,
    pub(super) findings: Vec<Finding>,
    seen: HashSet<Seen>,
    commit: Option<String>,
    place: String,
    /// A new file whose name has not been checked yet: its first header line.
    unnamed: Option<String>,
    header: String,
    hunk: Option<Hunk>,
    message: bool,
    class: Class,
    text: String,
    /// Byte offset, line number, and whether the line is added.
    lines: Vec<(usize, usize, bool)>,
}

impl<'a> Scan<'a> {
    pub(super) fn new(checker: &'a Checker) -> Self {
        Self {
            checker,
            findings: Vec::new(),
            seen: HashSet::new(),
            commit: None,
            place: String::new(),
            unnamed: None,
            header: String::new(),
            hunk: None,
            message: false,
            class: Class::Skip,
            text: String::new(),
            lines: Vec::new(),
        }
    }

    pub(super) async fn read(&mut self, input: impl AsyncRead + Unpin) -> Result<()> {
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
        let mut parts = line[1..].splitn(4, |b| *b == 0);
        let id = parts.next().map(trimmed).context("Unexpected patch")?;
        ensure!(
            matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "Unexpected patch"
        );
        self.commit = Some(id);
        for place in ["commit author", "committer"] {
            let who = parts.next().map(trimmed).context("Unexpected patch")?;
            self.whole(place, &who);
        }
        self.place = "commit message".into();
        let rest = parts.next().context("Unexpected patch")?.to_vec();
        self.message_line(&rest)
    }

    fn message_line(&mut self, line: &[u8]) -> Result<()> {
        let number = self.lines.len() + 1;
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
        let clean = self.checker.matches(name, "").is_empty();
        if new {
            self.whole("a file name", name);
        }
        self.place = if clean {
            name.to_owned()
        } else {
            "a file with a secret in its name".into()
        };
    }

    fn whole(&mut self, place: &str, text: &str) {
        for found in self.checker.matches(text, "") {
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
        let checker = self.checker;
        let mut found: Vec<Match> = checker.matches(&self.text, &self.place);
        // Text in two-byte characters, and values that differ only in how
        // their lines end.
        for dropped in ['\0', '\r'] {
            if self.text.contains(dropped) {
                let short = self.text.replace(dropped, "");
                for mut hit in checker.matches(&short, &self.place) {
                    hit.range = original(&self.text, dropped, &hit.range);
                    found.push(hit);
                }
            }
        }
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
            return;
        }
        let cut = self
            .text
            .floor_char_boundary(self.text.len().saturating_sub(OVERLAP));
        let first = self
            .lines
            .partition_point(|(at, ..)| *at <= cut)
            .saturating_sub(1);
        self.text.drain(..cut);
        self.lines.drain(..first);
        for (at, ..) in &mut self.lines {
            *at = at.saturating_sub(cut);
        }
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
        if self.findings.len() < 1000 && self.seen.insert(key) {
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

/// The place in `text` of a range found after `dropped` was taken out.
fn original(text: &str, dropped: char, range: &Range<usize>) -> Range<usize> {
    let at = |want: usize| {
        let mut kept = 0;
        text.char_indices()
            .find(|(_, c)| {
                let here = *c != dropped && kept >= want;
                kept += if *c == dropped { 0 } else { c.len_utf8() };
                here
            })
            .map_or(text.len(), |(i, _)| i)
    };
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
