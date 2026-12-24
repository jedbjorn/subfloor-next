//! Who made a commit or a pull request: the shells whose work it carries,
//! such as `DEV 1 <dev1-example-app@subfloornext.local>`. The first is the
//! commit's author and all of them are co-authors, because a squash merge on
//! GitHub makes the merging account the author. What a harness or a model
//! writes about itself is taken out (`clean`).
use crate::{github::boundary::words::Words, runner::Job};
use sqlx::PgPool;
use std::path::Path;
use tokio::process::Command;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use uuid::Uuid;

/// Every address of ours. No account can claim it.
pub(crate) const DOMAIN: &str = "subfloornext.local";
/// Who makes the commits that only the server makes, and who records those
/// of a shell. A shell's address always has a `-`.
pub(crate) const NAME: &str = "Subfloor Next";
pub(crate) const EMAIL: &str = "server@subfloornext.local";

const TRAILER: &str = "Co-authored-by: ";

/// A role, with its seat where it has one.
#[derive(Clone, Debug, PartialEq, sqlx::FromRow)]
pub(crate) struct Shell {
    role: String,
    lane: Option<i32>,
}

impl Shell {
    pub(crate) fn name(&self) -> String {
        let role = match self.role.as_str() {
            "OPS" => "DevOps",
            role => role,
        };
        match self.lane {
            Some(lane) => format!("{role} {lane}"),
            None => role.to_owned(),
        }
    }

    /// `dev1`, `adm`, `devops`.
    fn slug(&self) -> String {
        self.name().to_ascii_lowercase().replace(' ', "")
    }
}

/// `DEV 1, DEV 2 and DEV 3`.
fn listed(shells: &[Shell]) -> String {
    let names: Vec<_> = shells.iter().map(Shell::name).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// Everyone whose work one commit or pull request carries.
#[derive(Clone, Debug)]
pub(crate) struct Credits {
    /// Each once, the one who did most of it first. Never empty.
    shells: Vec<Shell>,
    reviewer: Option<Shell>,
    project: String,
    id: Uuid,
}

impl Credits {
    fn people(&self) -> impl Iterator<Item = String> {
        self.shells
            .iter()
            .map(|s| format!("{} <{}-{}@{DOMAIN}>", s.name(), s.slug(), self.project))
    }

    /// `DEV 1 <dev1-example-app@subfloornext.local>`.
    pub(crate) fn author(&self) -> String {
        self.people().next().unwrap_or_default()
    }

    /// The text below a commit's first line, with everyone named at its end.
    /// The trailers of real people stay beside them, where Git reads them.
    pub(crate) fn sign(&self, body: &str) -> String {
        let text = clean(body);
        let mut lines: Vec<&str> = text.trim().lines().collect();
        // Signed before, for a commit that was never sent.
        while lines.last().is_some_and(|l| ours(l)) {
            lines.pop();
        }
        let mut out = lines.join("\n").trim_end().to_owned();
        let last = out.rsplit("\n\n").next().unwrap_or_default();
        out.push_str(match last {
            "" => "",
            block if trailers(block) => "\n",
            _ => "\n\n",
        });
        let names: Vec<_> = self.people().map(|p| format!("{TRAILER}{p}")).collect();
        out + &names.join("\n")
    }

    /// One line for the pull request.
    pub(crate) fn line(&self, reviewed: bool) -> String {
        match self.reviewer.as_ref().filter(|_| reviewed) {
            Some(by) => format!(
                "Made by {}, reviewed by {} in {NAME}.",
                listed(&self.shells),
                by.name()
            ),
            None => format!("Made by {} in {NAME}.", listed(&self.shells)),
        }
    }

    /// The same under addresses `held` finds nothing in. None when even the
    /// project's number does not help.
    pub(crate) fn fitting(mut self, held: impl Fn(&str) -> bool) -> Option<Self> {
        if self.people().any(|p| held(&p)) {
            self.project = numbered(self.id);
        }
        let still = self.people().any(|p| held(&p));
        (!still).then_some(self)
    }
}

fn ours(line: &str) -> bool {
    line.starts_with(TRAILER) && line.ends_with(&format!("@{DOMAIN}>"))
}

/// Whether Git reads this last paragraph as trailers.
fn trailers(block: &str) -> bool {
    let token = |line: &str| {
        line.split_once(": ").map(|(token, _)| {
            let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
            (!token.is_empty() && token.bytes().all(plain))
                .then(|| token.to_ascii_lowercase().ends_with("-by"))
        })
    };
    let tokens: Option<Vec<bool>> = block.lines().map(|l| token(l).flatten()).collect();
    tokens.is_some_and(|by| by.contains(&true))
}

// ------------------------------------------------------------ the project

fn numbered(id: Uuid) -> String {
    format!("project-{}", &id.simple().to_string()[..8])
}

/// Lower case letters, digits and single hyphens.
fn plain(name: &str) -> String {
    let mut out = String::new();
    for c in name.nfkd().filter(|c| !is_combining_mark(*c)) {
        let c = c.to_lowercase().next().unwrap_or(c);
        let whole = match c {
            'ß' => "ss",
            'æ' => "ae",
            'œ' => "oe",
            'ø' => "o",
            'ł' => "l",
            'đ' => "d",
            'þ' => "th",
            'ı' => "i",
            c if c.is_ascii_alphanumeric() => {
                out.push(c);
                continue;
            }
            _ if out.is_empty() || out.ends_with('-') => "",
            _ => "-",
        };
        out.push_str(whole);
    }
    // The part before an @ holds 64 characters, with the role.
    out.truncate(48);
    out.trim_end_matches('-').to_owned()
}

/// A project's part of the address: always the same for the same name. A word
/// its admins never want posted gets its replacement.
fn project_slug(name: &str, id: Uuid, words: &Words) -> String {
    let once = |text: &str| plain(&words.replaced(&words.replaced(text).replace('-', " ")));
    let slug = once(&once(name));
    if slug.is_empty() || words.hold(&slug) || words.hold(&slug.replace('-', " ")) {
        return numbered(id);
    }
    slug
}

// ------------------------------------------------------------ who it was

/// The seats whose turns changed what run `$1` carries: its own, those of
/// earlier turns in the same chat that no merge took, and of a sprint the
/// units on its branch, also those it took over from a stopped sprint. The
/// size of a change goes to whoever built it; repairs count after that.
const MADE: &str = "WITH RECURSIVE sprints AS (
        SELECT r.id,(r.delivery#>>'{linked,run}')::uuid AS earlier FROM runs r WHERE r.id=$1
        UNION SELECT r.id,(r.delivery#>>'{linked,run}')::uuid FROM sprints s JOIN runs r ON r.id=s.earlier),
    units AS (SELECT DISTINCT w.unit_run AS id FROM work_items w JOIN sprints s ON s.id=w.run_id
        WHERE w.unit_run IS NOT NULL AND w.landed IS NOT NULL),
    chat AS (SELECT x.id,CASE WHEN EXISTS(SELECT FROM units) THEN 0 ELSE
            greatest(octet_length(x.diff)-lag(octet_length(x.diff),1,0) OVER (ORDER BY x.created_at,x.id),0) END AS size
        FROM runs r JOIN runs x ON x.conversation_id=r.conversation_id AND (x.created_at,x.id)<=(r.created_at,r.id)
        WHERE r.id=$1 AND (x.id=r.id OR (x.kind IN ('build','sprint') AND x.diff<>'' AND NOT EXISTS(
            SELECT FROM pull_requests p JOIN runs m ON m.id=p.run_id
            WHERE p.state='merged' AND m.conversation_id=r.conversation_id AND m.id<>r.id AND m.created_at>=x.created_at)))),
    work AS (SELECT * FROM chat UNION ALL SELECT r.id,octet_length(r.diff) FROM units u JOIN runs r ON r.id=u.id),
    turns AS (
        SELECT w.*,'DEV'::text AS role,s.lane,s.started_at,s.step<>'repair' AS built
        FROM work w JOIN runs s ON s.parent_run=w.id LEFT JOIN work_items i ON i.id=s.item_id
        WHERE s.seat='DEV' AND s.step IN ('develop','unit','repair') AND s.lane IS NOT NULL
          AND s.started_at IS NOT NULL AND i.kind IS DISTINCT FROM 'report'
        UNION ALL
        SELECT w.*,c.role,coalesce(r.lane,c.lane),r.started_at,true
        FROM work w JOIN runs r ON r.id=w.id JOIN conversations c ON c.id=r.conversation_id WHERE NOT r.conducted),
    parts AS (SELECT t.*,CASE WHEN built THEN size::float8/count(*) FILTER (WHERE built) OVER (PARTITION BY id)
        ELSE 0 END AS part FROM turns t)
    SELECT role,lane FROM parts GROUP BY role,lane ORDER BY sum(part) DESC,min(started_at),role,lane";

/// Who made and who reviewed what this run carries. None without its project.
pub(crate) async fn of(db: &PgPool, run: Uuid) -> sqlx::Result<Option<Credits>> {
    let Some((id, name, role, lane)) = sqlx::query_as::<_, (Uuid, String, String, Option<i32>)>(
        "SELECT p.id,p.name,CASE WHEN r.conducted THEN 'DEV' ELSE c.role END,
            coalesce(r.lane,CASE WHEN c.role='DEV' OR NOT r.conducted THEN c.lane END)
         FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id WHERE r.id=$1",
    )
    .bind(run)
    .fetch_optional(db)
    .await?
    else {
        return Ok(None);
    };
    let mut shells: Vec<Shell> = sqlx::query_as(MADE).bind(run).fetch_all(db).await?;
    if shells.is_empty() {
        // Work from before turns had seats.
        shells.push(Shell { role, lane });
    }
    let reviewer = sqlx::query_as(
        "SELECT seat AS role,lane FROM runs WHERE parent_run=$1 AND step='review' AND seat='REV'
         AND lane IS NOT NULL ORDER BY created_at DESC,id DESC LIMIT 1",
    )
    .bind(run)
    .fetch_optional(db)
    .await?;
    Ok(Some(Credits {
        shells,
        reviewer,
        project: project_slug(&name, id, &Words::load(db, id).await?),
        id,
    }))
}

/// The one shell a turn or a step of reviewed work runs as.
pub(crate) async fn turn(db: &PgPool, run: Uuid) -> sqlx::Result<Option<String>> {
    let row: Option<(Uuid, String, String, Option<i32>)> = sqlx::query_as(
        "SELECT p.id,p.name,coalesce(r.seat,c.role),coalesce(r.lane,CASE WHEN r.seat IS NULL THEN c.lane END)
         FROM runs r JOIN runs e ON e.id=coalesce(r.parent_run,r.id)
         JOIN conversations c ON c.id=e.conversation_id JOIN projects p ON p.id=c.project_id WHERE r.id=$1",
    )
    .bind(run)
    .fetch_optional(db)
    .await?;
    let Some((id, name, role, lane)) = row else {
        return Ok(None);
    };
    let credits = Credits {
        shells: vec![Shell { role, lane }],
        reviewer: None,
        project: project_slug(&name, id, &Words::load(db, id).await?),
        id,
    };
    Ok(Some(credits.author()))
}

/// Let the Git commits of a turn's own shell name the shell, not the person
/// whose computer it is. The person's settings count otherwise, and a
/// project's or a command's own name still comes first.
pub(crate) fn commits(cmd: &mut Command, dir: &Path, job: &Job) -> std::io::Result<()> {
    let Some(author) = job.author.as_deref().filter(|_| job.shell()) else {
        return Ok(());
    };
    let (name, email) = split(author);
    let file = dir.join("gitconfig");
    let text = format!(
        "[include]\n\tpath = ~/.config/git/config\n[include]\n\tpath = ~/.gitconfig\n\
         [user]\n\tname = {name}\n\temail = {email}\n"
    );
    std::fs::write(&file, text)?;
    cmd.env("GIT_CONFIG_GLOBAL", file);
    Ok(())
}

/// `Name <address>` as its two parts.
pub(crate) fn split(author: &str) -> (&str, &str) {
    let (name, email) = author.split_once(" <").unwrap_or((author, ""));
    (name, email.trim_end_matches('>'))
}

// ------------------------------------------------- what tools say of themselves

/// Harnesses, assistants and models, as they sign.
const TOOLS: &[&str] = &[
    "claude",
    "claude code",
    "codex",
    "codex cli",
    "openai codex",
    "opencode",
    "chatgpt",
    "copilot",
    "github copilot",
    "cursor",
    "cursor agent",
    "cursoragent",
    "gemini",
    "gemini cli",
];
const MODELS: &[&str] = &[
    "claude opus",
    "claude sonnet",
    "claude haiku",
    "claude fable",
    "gpt-",
    "deepseek",
    "qwen",
    "kimi",
    "glm-",
    "gemini-",
];
const PROVIDERS: &[&str] = &[
    "anthropic.com",
    "claude.ai",
    "claude.com",
    "openai.com",
    "chatgpt.com",
    "opencode.ai",
    "cursor.com",
    "deepseek.com",
    "moonshot.ai",
    "mistral.ai",
    "x.ai",
    "z.ai",
];
const SESSIONS: &[&str] = &[
    "https://claude.ai/code/session",
    "https://claude.ai/share/",
    "https://chatgpt.com/codex/",
    "https://chatgpt.com/s/",
    "https://opencode.ai/s/",
    "https://opncd.ai/s/",
];

fn model(name: &str) -> bool {
    MODELS.iter().any(|m| name.starts_with(m)) || name.starts_with("claude-")
}

fn tool(name: &str) -> bool {
    TOOLS.contains(&name.trim_end_matches("[bot]")) || model(name)
}

/// `Claude <noreply@anthropic.com>`, in small letters: a tool, not a person
/// who is called that or who works there.
fn signature(value: &str) -> bool {
    let (name, email) = split(value);
    let name = name.trim();
    let Some((user, domain)) = email.split_once('@') else {
        return tool(name);
    };
    if domain == DOMAIN {
        return false;
    }
    let provider = PROVIDERS
        .iter()
        .any(|p| domain == *p || domain.ends_with(&format!(".{p}")));
    let nobody = matches!(user, "noreply" | "no-reply" | "donotreply");
    let account = domain == "users.noreply.github.com";
    model(name) || (provider && (nobody || tool(name) || tool(user))) || (account && tool(name))
}

/// The text of `[text](link)`, or the words themselves.
fn unlinked(text: &str) -> &str {
    text.strip_prefix('[')
        .and_then(|t| t.strip_suffix(')'))
        .and_then(|t| t.split_once("]("))
        .map_or(text, |(words, _)| words)
}

fn session(text: &str) -> bool {
    let link = (text.strip_prefix('[').and_then(|t| t.split_once("](")))
        .map_or(text, |(_, link)| link.trim_end_matches(')'));
    !link.contains(char::is_whitespace) && SESSIONS.iter().any(|s| link.starts_with(s))
}

/// What one whole line says.
enum Said {
    /// A tool's own name or advertisement.
    Signature,
    /// A link to the session, which only its owner can open.
    Session,
    Else,
}

fn said(line: &str) -> Said {
    let lower = line.trim().to_ascii_lowercase();
    if session(&lower) {
        return Said::Session;
    }
    if let Some((token, value)) = lower.split_once(':') {
        let value = value.trim();
        match token {
            _ if token.ends_with("session") && session(value) => return Said::Session,
            "co-authored-by" | "signed-off-by" | "co-developed-by" | "assisted-by"
            | "generated-by" | "generated-with" | "made-with"
                if signature(value) =>
            {
                return Said::Signature;
            }
            _ => {}
        }
    }
    // An emoji or emphasis can stand around it. A quote or code cannot: then
    // the text is about such a line.
    let around = |c: char| !c.is_ascii() || matches!(c, ' ' | '*' | '_');
    let words = lower.trim_start_matches(around);
    let words = words.trim_end_matches(|c| around(c) || matches!(c, '.' | '!'));
    let made = ["generated", "created", "written", "made", "authored"]
        .iter()
        .find_map(|v| words.strip_prefix(v))
        .and_then(|w| w.strip_prefix(" with ").or(w.strip_prefix(" by ")));
    match made {
        Some(by) if tool(unlinked(by)) => Said::Signature,
        _ => Said::Else,
    }
}

/// A commit message or pull request text without the lines a harness or a
/// model adds about itself. Code, quotes and a line that a sentence
/// introduces ("It adds:") are about such a line, and stay.
pub(crate) fn clean(text: &str) -> String {
    let fence = |line: &str| {
        let line = line.trim_start();
        line.starts_with("```") || line.starts_with("~~~")
    };
    // A fence that never closes holds nothing.
    let mut fences = text.lines().filter(|l| fence(l)).count() / 2 * 2;
    let (mut code, mut removed) = (false, false);
    let mut kept: Vec<&str> = Vec::new();
    for line in text.lines() {
        if fences > 0 && fence(line) {
            fences -= 1;
            code = !code;
        } else if !code && !line.starts_with("    ") && !line.starts_with('\t') {
            let introduced = || {
                let before = kept.iter().rev().find(|l| !l.trim().is_empty());
                before.is_some_and(|l| l.trim_end().ends_with(':'))
            };
            let gone = match said(line) {
                Said::Session => true,
                Said::Signature => !introduced(),
                Said::Else => false,
            };
            if gone {
                removed = true;
                continue;
            }
        }
        let blank = |l: &&str| l.trim().is_empty();
        if removed && !code && line.trim().is_empty() && kept.last().is_none_or(blank) {
            continue;
        }
        kept.push(line);
    }
    if !removed {
        return text.to_owned();
    }
    // The rule above the line that is gone.
    while kept
        .last()
        .is_some_and(|l| matches!(l.trim(), "" | "---" | "***"))
    {
        kept.pop();
    }
    kept.join("\n")
}

#[cfg(test)]
mod tests;
