//! A chat's worktree goes by itself: once its work is merged, and otherwise
//! once the chat was quiet for a week. No agent turn and no
//! question. What matters is in the database or the remote repository by then,
//! and the next turn of the chat gets its folder back.
//!
//! Two things make that safe. Whoever uses a chat's worktree is in the
//! database first and then calls `open`, and `open` and the removal take turns
//! per chat. So a removal sees every user that came before it, and every later
//! one finds the folder in place or waits here until it is.
mod shared;

use crate::{
    App,
    conductor::parallel,
    github::watch::secs,
    loops::{Later, On, run_loop},
    runner::{self, follow, keep, kept},
    vault::scrub,
};
use anyhow::{Context, Result, ensure};
use sqlx::PgPool;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

/// How often the server looks, and how long it leaves a folder it could not
/// clear away alone, doubling up to 32 times.
const LOOK: f64 = 60.0;
const RETRY: (f64, f64) = (300.0, 9600.0);
const DAY: f64 = 86_400.0;
/// Closing a chat leaves this interval and the compatible session alone.
const QUIET: f64 = 7.0 * DAY;
/// A folder put back for a turn stays this long after the last one.
const AGAIN: f64 = 3_600.0;
/// A folder without a chat may be one whose chat is just being recorded.
const YOUNG: u64 = 3_600;
/// How often the server measures compiled code, and how much of it stays: in
/// all worktrees together, and in the kept folders of checks and jobs.
const MEASURE: f64 = 900.0;
const BUILT: u64 = 40 << 30;
const KEPT: u64 = 20 << 30;
/// Leftover files listed by name.
const NAMED: usize = 200;

static WAKE: Notify = Notify::const_new();
type Slots = HashMap<Uuid, Arc<tokio::sync::Mutex<()>>>;
static SLOTS: LazyLock<Mutex<Slots>> = LazyLock::new(Mutex::default);

fn slot(chat: Uuid) -> Arc<tokio::sync::Mutex<()>> {
    let mut slots = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    slots.retain(|_, slot| Arc::strong_count(slot) > 1);
    slots.entry(chat).or_default().clone()
}

/// Look now after a merge.
pub(crate) fn wake() {
    WAKE.notify_one();
}

fn folder(app: &App) -> PathBuf {
    app.cfg.state.join("worktrees")
}

/// What `open` did, for the turn that needs to know.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Opened {
    AsItWas,
    /// A new checkout of the default branch: the earlier work is merged.
    Fresh,
    /// The files of this chat as they were.
    Restored,
}

impl Opened {
    pub(crate) fn note(self) -> &'static str {
        match self {
            Self::AsItWas => "",
            Self::Fresh => {
                "Your earlier work in this chat is merged. This checkout is new, from the current default branch: ignored files such as installed dependencies and build output are not in it, and files you had only under shared/ are in the project's own shared folder.\n"
            }
            Self::Restored => {
                "This checkout was put back with your changes as they were. Ignored files such as installed dependencies and build output are not in it, and files you had only under shared/ are in the project's own shared folder.\n"
            }
        }
    }
}

/// Have the chat's worktree in place, before anything uses it. The user must
/// already be on record: a running turn, a claimed compaction.
pub(crate) async fn open(app: &App, chat: Uuid) -> Result<Opened> {
    let slot = slot(chat);
    let _turn = slot.lock().await;
    type Gone = (
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<Vec<u8>>,
        Option<String>,
    );
    let gone: Option<Gone> = sqlx::query_as(
        "SELECT p.path,s.landed,s.base,s.head,s.tree,s.patch,s.brought FROM worktree_states s
         JOIN conversations c ON c.id=s.conversation_id JOIN projects p ON p.id=c.project_id
         WHERE s.conversation_id=$1 AND s.restored_at IS NULL",
    )
    .bind(chat)
    .fetch_optional(&app.db)
    .await?;
    let Some((repo, landed, base, head, tree, patch, brought)) = gone else {
        return Ok(Opened::AsItWas);
    };
    let path = folder(app).join(chat.to_string());
    let back = async {
        let repo = tokio::fs::canonicalize(&repo).await?;
        // Whatever is there is what a cut-off removal or restore left.
        keep::bury(Some(&repo), &path).await?;
        let opened = if let (Some(base), Some(head), Some(tree)) = (base, head, tree) {
            let place = keep::Place {
                base,
                head,
                brought: brought.unwrap_or_default(),
            };
            let patch = patch.unwrap_or_default();
            keep::restore(&repo, &path, &place, &tree, &patch).await?;
            Opened::Restored
        } else {
            let landed = landed.context("No record of the merge")?;
            keep::fresh(&repo, &path, &landed).await?;
            Opened::Fresh
        };
        pause(app, "restored").await;
        sqlx::query(
            "UPDATE worktree_states SET restored_at=now(),landed=NULL,base=NULL,head=NULL,tree=NULL,
                patch=NULL,brought=NULL WHERE conversation_id=$1",
        )
        .bind(chat)
        .execute(&app.db)
        .await?;
        if let Err(error) = keep::let_go(&repo, &chat.to_string()).await {
            // The next look finds them.
            eprintln!("Could not release the refs of chat {chat}: {error:#}");
        }
        anyhow::Ok(opened)
    };
    back.await.context("Could not put this chat's files back")
}

/// The same for the chat of a run.
pub(crate) async fn open_for(app: &App, run: Uuid) -> Result<Opened> {
    let chat = sqlx::query_scalar("SELECT conversation_id FROM runs WHERE id=$1")
        .bind(run)
        .fetch_one(&app.db)
        .await?;
    open(app, chat).await
}

/// Before a pull request for work whose files were saved and cleared away:
/// put them back, for whatever GitHub's checks and people ask next. Work that
/// is merged has nothing to put back.
pub(crate) async fn put_back(app: &App, run: Uuid) -> Result<()> {
    let saved: Option<Uuid> = sqlx::query_scalar(
        "SELECT s.conversation_id FROM worktree_states s JOIN runs r ON r.conversation_id=s.conversation_id
         WHERE r.id=$1 AND s.restored_at IS NULL AND s.tree IS NOT NULL",
    )
    .bind(run)
    .fetch_optional(&app.db)
    .await?;
    if let Some(chat) = saved {
        open(app, chat).await?;
    }
    Ok(())
}

/// What the database says about a chat that has a folder.
#[derive(sqlx::FromRow, Clone)]
struct Facts {
    id: Uuid,
    project: Uuid,
    path: String,
    /// The folder there is a leftover of a removal.
    gone: bool,
    busy: bool,
    waiting: bool,
    /// Seconds since anything happened in the chat.
    idle: f64,
    /// The folder was put back at some time, and after its last edit.
    restored: bool,
    renewed: bool,
    /// The last run that edits, and what was approved of it.
    run: Option<Uuid>,
    tree: Option<String>,
    /// What to look for on the default branch: the unit's sprint or itself.
    whole_run: Option<Uuid>,
    whole: Option<String>,
    whole_base: Option<String>,
    merged: bool,
    merge_sha: Option<String>,
    /// The server is still at what follows a merge.
    following: bool,
}

const TREE: &str = "coalesce(r.delivery#>>'{rounds,-1,tree}',r.checks#>>'{0,tree}',
    substring(r.verification from 'Candidate tree ([0-9a-f]{40,64})'))";
const FROM: &str = "coalesce(r.delivery#>>'{rounds,-1,base}',
    substring(r.verification from 'Base commit ([0-9a-f]{40,64})'))";

async fn facts(db: impl sqlx::PgExecutor<'_>, chats: &[Uuid]) -> Result<Vec<Facts>> {
    let (whole, whole_base) = (TREE.replace("r.", "w."), FROM.replace("r.", "w."));
    Ok(sqlx::query_as(&format!(
        "SELECT c.id,p.id AS project,p.path,s.conversation_id IS NOT NULL AND s.restored_at IS NULL AS gone,
            EXISTS(SELECT FROM runs r WHERE r.conversation_id=c.id AND (r.status='queued'
                OR r.job_wake='pending' OR r.input_open OR (r.status='running' AND (NOT r.conducted
                    OR EXISTS(SELECT FROM runs t WHERE t.parent_run=r.id AND t.status IN ('queued','running'))))
                OR EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id AND j.state IN ('queued','running'))
                OR EXISTS(SELECT FROM box_leases l WHERE l.run_id=r.id)))
              OR EXISTS(SELECT FROM chat_compactions k WHERE k.conversation_id=c.id AND k.status IN ('queued','running'))
              OR EXISTS(SELECT FROM chat_closings k WHERE k.conversation_id=c.id AND k.status IN ('queued','running')) AS busy,
            EXISTS(SELECT FROM runs r WHERE r.conversation_id=c.id AND (r.status='running'
                OR EXISTS(SELECT FROM acceptance_checks a WHERE a.run_id=r.id AND a.status IN ('queued','running'))))
              OR coalesce((SELECT r.status='blocked' FROM runs r WHERE r.conversation_id=c.id
                  ORDER BY r.created_at DESC,r.id DESC LIMIT 1),false)
              OR EXISTS(SELECT FROM questions q WHERE q.conversation_id=c.id AND q.status='open') AS waiting,
            extract(epoch FROM now()-greatest(c.updated_at,s.restored_at,
                (SELECT max(greatest(r.created_at,r.finished_at)) FROM runs r WHERE r.conversation_id=c.id),
                (SELECT max(greatest(t.created_at,t.finished_at)) FROM runs t JOIN runs r ON r.id=t.parent_run
                 WHERE r.conversation_id=c.id)))::float8 AS idle,
            s.restored_at IS NOT NULL AS restored,
            coalesce(s.restored_at>e.finished_at,false) AS renewed,
            e.id AS run,e.tree,w.id AS whole_run,{whole} AS whole,{whole_base} AS whole_base,
            coalesce(m.merged,false) AS merged,m.merge_sha,coalesce(m.following,false) AS following
         FROM conversations c JOIN projects p ON p.id=c.project_id
         LEFT JOIN worktree_states s ON s.conversation_id=c.id
         LEFT JOIN LATERAL (
            SELECT r.id,r.finished_at,{TREE} AS tree,(SELECT i.run_id FROM work_items i
                WHERE i.unit_run=r.id AND i.landed IS NOT NULL AND NOT i.skipped LIMIT 1) AS sprint
            FROM runs r WHERE r.conversation_id=c.id AND r.kind IN ('build','sprint')
            ORDER BY r.created_at DESC,r.id DESC LIMIT 1) e ON true
         LEFT JOIN runs w ON w.id=coalesce(e.sprint,e.id)
         LEFT JOIN LATERAL (
            SELECT true AS merged,g.merge_sha,g.id IS NOT NULL AND g.followed_at IS NULL AS following
            FROM pull_requests q LEFT JOIN merges g ON g.pull_request=q.id AND g.state='merged'
            WHERE q.run_id IN (e.id,w.id) AND (q.state='merged' OR g.id IS NOT NULL)
            ORDER BY g.merge_sha IS NULL LIMIT 1) m ON true
         WHERE c.id=ANY($1)"
    ))
    .bind(chats)
    .fetch_all(db)
    .await?)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Due {
    No,
    /// Its work may be on the default branch already.
    Merged,
    /// It is not merged, and nobody needs the folder now.
    Quiet,
}

impl Facts {
    /// `landed`: its work is on the default branch.
    fn due(&self, landed: bool) -> Due {
        let quiet = self.idle >= QUIET;
        if self.busy
            || (self.waiting && !quiet)
            || (self.restored && self.idle < AGAIN)
            || self.following
        {
            Due::No
        } else if landed {
            Due::Merged
        } else if quiet {
            Due::Quiet
        } else {
            Due::No
        }
    }
}

/// What the worker remembers between looks. A restart only looks again.
#[derive(Default)]
struct Memory {
    /// Folders it could not clear away.
    later: Later,
    /// By run: where the default branch was, and the commit with its tree.
    seen: HashMap<Uuid, (Vec<String>, Option<String>)>,
    /// In this look: where each project's default branch is.
    heads: HashMap<PathBuf, Vec<String>>,
    /// When it last measured compiled code, or first looked.
    measured: Option<Instant>,
}

impl Memory {
    /// The commit of the default branch with this approved work: someone
    /// merged it by hand.
    async fn landed(
        &mut self,
        repo: &Path,
        run: Uuid,
        base: Option<&str>,
        tree: Option<&str>,
    ) -> Result<Option<String>> {
        let (Some(base), Some(tree)) = (base, tree) else {
            return Ok(None);
        };
        let heads = match self.heads.get(repo) {
            Some(heads) => heads.clone(),
            None => {
                let heads = follow::default_heads(repo).await?;
                self.heads.insert(repo.to_owned(), heads.clone());
                heads
            }
        };
        if let Some((then, found)) = self.seen.get(&run)
            && *then == heads
        {
            return Ok(found.clone());
        }
        let found = keep::landed(repo, &heads, base, tree).await?;
        self.seen.insert(run, (heads, found.clone()));
        Ok(found)
    }

    fn failed(&mut self, id: Uuid) {
        self.later.failed(id, secs(RETRY.0), secs(RETRY.1), None);
    }
}

pub(crate) async fn worker(app: App, stop: watch::Receiver<bool>) {
    run_loop(
        &app,
        stop,
        On {
            name: "The worktrees",
            hears: &[],
            wake: Some(&WAKE),
        },
        Memory::default(),
        |app, stop, memory| {
            Box::pin(async move {
                // Nothing waits for a long removal when the server stops.
                tokio::select! {
                    biased;
                    _ = stop.wait_for(|s| *s) => {}
                    result = look(app, memory) => result?,
                }
                Ok(Duration::from_secs_f64(secs(LOOK).max(0.2)))
            })
        },
    )
    .await;
}

async fn look(app: &App, memory: &mut Memory) -> Result<()> {
    memory.heads.clear();
    let root = folder(app);
    // Names of our own only; whatever else is there is not ours.
    let mut chats = Vec::new();
    for entry in std::fs::read_dir(&root)?.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        if let Some(id) = keep::buried(name).and_then(own) {
            // Out of its place already. `open` and a removal clear it too.
            let slot = slot(id);
            let _turn = slot.lock().await;
            if let Err(error) = keep::clear(&entry.path()).await {
                eprintln!("Could not remove {name}: {error:#}");
            }
        } else if let Some(id) = own(name) {
            chats.push(id);
        }
    }
    let known = facts(&app.db, &chats).await?;
    for chat in &known {
        if memory.later.waits(chat.id) {
            continue;
        }
        match tidy(app, memory, chat).await {
            Ok(()) => {
                memory.later.done(chat.id);
            }
            Err(error) => {
                eprintln!("Kept the worktree of chat {} for now: {error:#}", chat.id);
                memory.failed(chat.id);
            }
        }
    }
    let saved: Vec<Uuid> = sqlx::query_scalar(
        "SELECT conversation_id FROM worktree_states WHERE restored_at IS NULL AND tree IS NOT NULL",
    )
    .fetch_all(&app.db)
    .await?;
    for chat in facts(&app.db, &saved).await? {
        if !memory.later.waits(chat.id)
            && let Err(error) = settle(app, memory, &chat).await
        {
            eprintln!(
                "Kept the saved files of chat {} for now: {error:#}",
                chat.id
            );
            memory.failed(chat.id);
        }
    }
    let there: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM conversations WHERE id=ANY($1)")
        .bind(&chats)
        .fetch_all(&app.db)
        .await?;
    chats.retain(|id| !there.contains(id) && !memory.later.waits(*id));
    orphans(app, memory, &root, chats).await?;
    sqlx::query(
        "DELETE FROM worktree_leftovers WHERE patch IS NOT NULL AND saved_at<now()-interval '30 days'",
    )
    .execute(&app.db)
    .await?;
    // Not right after a start: that reads no worktrees.
    let measured = memory.measured.get_or_insert_with(Instant::now);
    if measured.elapsed().as_secs_f64() >= secs(MEASURE) {
        *measured = Instant::now();
        trim(app, None, BUILT).await?;
        kept::trim(None, KEPT).await?;
    }
    shared::expire(app).await
}

/// Take Cargo's build folders out of the chats' worktrees, the longest unused
/// first, until the rest fits `limit`: of one project, or of all together.
/// The next turn compiles again. Returns the bytes that went.
pub(crate) async fn trim(app: &App, project: Option<Uuid>, limit: u64) -> Result<u64> {
    let root = folder(app);
    let chats: Vec<Uuid> = std::fs::read_dir(&root)?
        .flatten()
        .filter_map(|entry| own(entry.file_name().to_str()?))
        .collect();
    let mut found = Vec::new();
    for chat in facts(&app.db, &chats).await? {
        if chat.gone || project.is_some_and(|id| id != chat.project) {
            continue;
        }
        // One that Git cannot read has other problems, told elsewhere.
        let Ok(dirs) = kept::built(&root.join(chat.id.to_string())).await else {
            continue;
        };
        let (dirs, bytes) = tokio::task::spawn_blocking(move || {
            let bytes = dirs.iter().map(|dir| kept::size(dir)).sum::<u64>();
            (dirs, bytes)
        })
        .await?;
        if !dirs.is_empty() {
            found.push((chat, dirs, bytes));
        }
    }
    found.sort_by(|a, b| b.0.idle.total_cmp(&a.0.idle));
    let mut left: u64 = found.iter().map(|f| f.2).sum();
    let mut freed = 0;
    for (chat, dirs, bytes) in found {
        if left <= limit {
            break;
        }
        // A turn that starts now waits in `open` until this is done.
        let slot = slot(chat.id);
        let _turn = slot.lock().await;
        let now = facts(&app.db, &[chat.id]).await?;
        let idle = now
            .first()
            .is_some_and(|c| !c.gone && !c.busy && !c.waiting);
        if !idle || in_use(root.join(chat.id.to_string())).await?.is_some() {
            continue;
        }
        for dir in dirs {
            keep::clear(&dir).await?;
        }
        left -= bytes;
        freed += bytes;
    }
    Ok(freed)
}

/// A chat's folder has its ID as Postgres writes it.
fn own(name: &str) -> Option<Uuid> {
    Uuid::parse_str(name)
        .ok()
        .filter(|id| id.to_string() == name)
}

async fn tidy(app: &App, memory: &mut Memory, chat: &Facts) -> Result<()> {
    let path = folder(app).join(chat.id.to_string());
    if chat.gone {
        // A removal was cut off, or a restore. Or one is at work right now:
        // then the row says so once it is our turn.
        let slot = slot(chat.id);
        let _turn = slot.lock().await;
        let gone = sqlx::query_scalar::<_, bool>(
            "SELECT restored_at IS NULL FROM worktree_states WHERE conversation_id=$1",
        )
        .bind(chat.id)
        .fetch_optional(&app.db)
        .await?;
        if gone == Some(true) {
            keep::bury(Some(Path::new(&chat.path)), &path).await?;
        }
        return Ok(());
    }
    // Cheap answers first: most chats need no look at Git at all.
    if chat.due(true) == Due::No {
        return Ok(());
    }
    let repo = tokio::fs::canonicalize(&chat.path)
        .await
        .context("The project folder is not there")?;
    let landed = landed(app, memory, chat, &repo).await?;
    if chat.due(landed.is_some()) == Due::No {
        return Ok(());
    }
    remove(app, chat, &repo, &path, landed).await
}

/// Work that was merged after its worktree was saved and removed: when there
/// is nothing in what was saved but that work, the chat goes on from the merge.
async fn settle(app: &App, memory: &mut Memory, chat: &Facts) -> Result<()> {
    let whole: Option<bool> = sqlx::query_scalar(
        "SELECT tree=$2 FROM worktree_states WHERE conversation_id=$1 AND restored_at IS NULL",
    )
    .bind(chat.id)
    .bind(&chat.tree)
    .fetch_optional(&app.db)
    .await?
    .flatten();
    if whole != Some(true) || chat.due(true) == Due::No {
        return Ok(());
    }
    let repo = tokio::fs::canonicalize(&chat.path).await?;
    let Some(landed) = landed(app, memory, chat, &repo).await? else {
        return Ok(());
    };
    let slot = slot(chat.id);
    let _turn = slot.lock().await;
    // The refs of it go with the next look at the project's.
    sqlx::query(
        "UPDATE worktree_states SET landed=$2,base=NULL,head=NULL,tree=NULL,patch=NULL,brought=NULL
         WHERE conversation_id=$1 AND restored_at IS NULL",
    )
    .bind(chat.id)
    .bind(landed)
    .execute(&app.db)
    .await?;
    Ok(())
}

/// The commit of the default branch that has the chat's last work, if any.
async fn landed(
    app: &App,
    memory: &mut Memory,
    chat: &Facts,
    repo: &Path,
) -> Result<Option<String>> {
    if chat.merged {
        return Ok(Some(merge_of(app, chat, repo).await?));
    }
    let Some(run) = chat.whole_run else {
        return Ok(None);
    };
    let (base, tree) = (chat.whole_base.as_deref(), chat.whole.as_deref());
    memory.landed(repo, run, base, tree).await
}

/// A commit this clone has with the merged work in it.
async fn merge_of(app: &App, chat: &Facts, repo: &Path) -> Result<String> {
    if let Some(sha) = &chat.merge_sha
        && keep::tree(repo, sha).await.is_some()
    {
        return Ok(sha.clone());
    }
    // Merged on GitHub, or the fetch after the merge did not work out.
    let run = chat.whole_run.context("No run")?;
    let project = parallel::project(app, run).await?;
    let have = chat.whole_base.as_deref().context("No base commit")?;
    let merges: Vec<_> = chat.merge_sha.iter().cloned().collect();
    parallel::default_branch(app, &project, have, &merges)
        .await
        .context("The merge is not on this computer yet")
}

/// Save what is not saved anywhere, then take the folder away.
async fn remove(
    app: &App,
    chat: &Facts,
    repo: &Path,
    path: &Path,
    landed: Option<String>,
) -> Result<()> {
    let slot = slot(chat.id);
    let _turn = slot.lock().await;
    let place = keep::place_of(path).await?;
    let head = keep::tree(repo, &place.head)
        .await
        .context("The worktree's commit is missing")?;
    // Merged work is measured from what was approved of it, a checkout that
    // came after it from where that started, and other work from its commit.
    let merged = landed.is_some();
    let from = match (merged, &chat.tree) {
        (true, Some(tree)) if !chat.renewed => keep::tree(repo, tree).await,
        (true, _) => keep::tree(repo, &place.base).await,
        (false, _) => None,
    }
    .unwrap_or_else(|| head.clone());

    let mut git = keep::shared_in(repo, &head).await.unwrap_or_default();
    if let Some(tree) = if merged {
        Some(&from)
    } else {
        chat.tree.as_ref()
    } {
        git.extend(keep::shared_in(repo, tree).await.unwrap_or_default());
    }
    let bring = {
        let (path, repo, id) = (path.to_owned(), repo.to_owned(), chat.id);
        tokio::task::spawn_blocking(move || shared::plan(&path, &repo, id, &git)).await??
    };
    let apart = bring.names.clone();
    let mut state =
        keep::State::read(path, &from, if merged { apart.clone() } else { Vec::new() }).await?;
    let mut patch = state.patch().await?;
    if patch.is_none() && !merged && !apart.is_empty() {
        // Without the files that go to the project's shared/ it may fit.
        state = keep::State::read(path, &from, apart).await?;
        patch = state.patch().await?;
    }
    let secret = |patch: &Vec<u8>| scrub::contains_secret(&String::from_utf8_lossy(patch));
    let mut left = None;
    if merged {
        let changes = state.changes().await?;
        if !changes.is_empty() {
            let patch = patch.take().filter(|p| !p.is_empty() && !secret(p));
            left = Some((changes, patch));
        }
    } else {
        ensure!(
            state.nested.is_empty(),
            "It has repositories with changes of their own in it: {}",
            state.nested.join(", ")
        );
        let patch = patch.as_ref().context("Its changes are over 64 MiB")?;
        ensure!(!secret(patch), "Its changes hold a value of the vault");
    }
    shared::bring(&app.db, chat.project, repo, bring).await?;

    let mut tx = app.db.begin().await?;
    // The lock a new turn takes as well. Someone has it: another time.
    sqlx::query("SELECT FROM conversations WHERE id=$1 FOR UPDATE NOWAIT")
        .bind(chat.id)
        .execute(&mut *tx)
        .await
        .context("The chat is in use")?;
    let now = facts(&mut *tx, &[chat.id]).await?;
    let still = now
        .first()
        .is_some_and(|now| now.run == chat.run && now.due(merged) != Due::No);
    if !still {
        return Ok(());
    }
    if let Some(user) = in_use(path.to_owned()).await? {
        anyhow::bail!("Process {user} uses it");
    }
    ensure!(state.stands().await?, "Its files are changing");
    if merged {
        if let Some((changes, patch)) = left {
            save_leftovers(
                &mut *tx,
                chat.run.context("No run to save the worktree edits for.")?,
                &from,
                "cleanup",
                changes,
                patch,
                &state.nested,
            )
            .await?;
        }
    } else {
        keep::hold(repo, &chat.id.to_string(), &place).await?;
    }
    sqlx::query(
        "INSERT INTO worktree_states(conversation_id,landed,base,head,tree,patch,brought)
         VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (conversation_id) DO UPDATE SET
            removed_at=now(),restored_at=NULL,landed=EXCLUDED.landed,base=EXCLUDED.base,
            head=EXCLUDED.head,tree=EXCLUDED.tree,patch=EXCLUDED.patch,brought=EXCLUDED.brought",
    )
    .bind(chat.id)
    .bind(&landed)
    .bind((!merged).then_some(&place.base))
    .bind((!merged).then_some(&place.head))
    .bind(state.tree.as_ref().filter(|_| !merged))
    .bind(patch)
    .bind((!merged).then_some(&place.brought))
    .execute(&mut *tx)
    .await?;
    pause(app, "saved").await;
    tx.commit().await?;
    pause(app, "recorded").await;
    keep::bury(Some(repo), path).await
}

async fn save_leftovers<'e>(
    db: impl sqlx::PgExecutor<'e>,
    run: Uuid,
    tree: &str,
    source: &str,
    mut changes: Vec<(String, u64)>,
    patch: Option<Vec<u8>>,
    nested: &[String],
) -> Result<()> {
    let (count, size) = (changes.len(), changes.iter().map(|c| c.1).sum::<u64>());
    changes.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
    changes.truncate(NAMED);
    let files: Vec<_> = changes
        .iter()
        .map(|(path, size)| {
            let dropped = source == "cleanup" && (patch.is_none() || nested.contains(path));
            serde_json::json!({"path": scrub::scrub(path), "size": size, "dropped": dropped})
        })
        .collect();
    sqlx::query(
        "INSERT INTO worktree_leftovers(run_id,tree,source,patch,files,count,size)
         SELECT $1,$2,$3,$4,$5,$6,$7
         WHERE $3<>'sync' OR NOT EXISTS(SELECT FROM worktree_leftovers
             WHERE run_id=$1 AND tree=$2 AND source=$3 AND patch=$4)",
    )
    .bind(run)
    .bind(tree)
    .bind(source)
    .bind(patch)
    .bind(serde_json::Value::Array(files))
    .bind(i32::try_from(count)?)
    .bind(i64::try_from(size)?)
    .execute(db)
    .await?;
    Ok(())
}

/// Keep the later work before Git replaces these files. Return the exact
/// tree Git must still find when it moves the checkout.
pub(crate) async fn before_sync(
    app: &App,
    run: Uuid,
    job: &runner::Job,
    before: &str,
    tip: &str,
    tree: &str,
    restarted: bool,
) -> Result<String> {
    let checkout = runner::git::Checkout::prepare(job).await?;
    let from = if restarted && checkout.base == tip {
        tree
    } else {
        before
    };
    let state = keep::State::before_sync(&checkout.path, from).await?;
    let current = state
        .tree
        .as_ref()
        .context("The later edits are too large for a saved patch.")?;
    ensure!(
        state.nested.is_empty(),
        "A nested checkout has edits a patch cannot save."
    );
    if current != from && current != tree {
        let patch = state
            .patch()
            .await?
            .context("The later edits are too large for a saved patch.")?;
        ensure!(
            !scrub::contains_secret(&String::from_utf8_lossy(&patch)),
            "The later edits contain a vault value. Remove it before syncing."
        );
        let mut tx = app.db.begin().await?;
        save_leftovers(
            &mut *tx,
            run,
            from,
            "sync",
            state.changes().await?,
            Some(patch),
            &[],
        )
        .await?;
        sqlx::query("DELETE FROM worktree_leftovers WHERE run_id=$1 AND source='publication'")
            .bind(run)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
    }
    Ok(current.clone())
}

/// A private note about the checkout when its saved tree went to GitHub.
pub(crate) async fn published(app: &App, run: Uuid, path: &Path, tree: &str) -> Result<()> {
    let changes = if path.is_dir() {
        keep::State::read(path, tree, Vec::new())
            .await?
            .changes()
            .await?
    } else {
        Vec::new()
    };
    let mut tx = app.db.begin().await?;
    sqlx::query("DELETE FROM worktree_leftovers WHERE run_id=$1 AND source='publication'")
        .bind(run)
        .execute(&mut *tx)
        .await?;
    if !changes.is_empty() {
        save_leftovers(&mut *tx, run, tree, "publication", changes, None, &[]).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// A process of this account with its program, its working folder or an open
/// file in there: a terminal, a server someone left running.
pub(crate) async fn in_use(path: PathBuf) -> Result<Option<u32>> {
    let find = move || {
        let within = |link: PathBuf| std::fs::read_link(link).is_ok_and(|to| to.starts_with(&path));
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .filter(|id| *id != std::process::id())
            .find(|id| {
                let own = PathBuf::from(format!("/proc/{id}"));
                within(own.join("cwd"))
                    || within(own.join("exe"))
                    || std::fs::read_dir(own.join("fd"))
                        .into_iter()
                        .flatten()
                        .flatten()
                        .any(|fd| within(fd.path()))
            })
    };
    Ok(tokio::task::spawn_blocking(find).await?)
}

/// Folders, list entries and refs of the server's own that belong to no chat
/// and no run any more.
async fn orphans(app: &App, memory: &mut Memory, root: &Path, strays: Vec<Uuid>) -> Result<()> {
    let projects: Vec<(Uuid, PathBuf)> =
        sqlx::query_as::<_, (Uuid, String)>("SELECT id,path FROM projects")
            .fetch_all(&app.db)
            .await?
            .into_iter()
            .filter_map(|(id, path)| Some((id, std::fs::canonicalize(path).ok()?)))
            .collect();
    for id in strays {
        let path = root.join(id.to_string());
        if let Err(error) = stray(app, &projects, &path, id).await {
            eprintln!("Kept the worktree {id} of no chat for now: {error:#}");
            memory.failed(id);
        }
    }
    for (id, repo) in &projects {
        if let Err(error) = lists(app, memory, root, *id, repo).await {
            eprintln!("Could not tidy the Git records of project {id}: {error:#}");
        }
    }
    Ok(())
}

async fn stray(app: &App, projects: &[(Uuid, PathBuf)], path: &Path, id: Uuid) -> Result<()> {
    let slot = slot(id);
    let _turn = slot.lock().await;
    let made = std::fs::symlink_metadata(path.join(".git"))
        .or_else(|_| std::fs::symlink_metadata(path))?
        .modified()?;
    if made.elapsed().unwrap_or_default().as_secs() < YOUNG {
        return Ok(());
    }
    if let Some(user) = in_use(path.to_owned()).await? {
        anyhow::bail!("Process {user} uses it");
    }
    let common = keep::owner(path).await;
    let project = projects
        .iter()
        .find(|(_, repo)| Some(repo.join(".git")) == common);
    if let Some((project, repo)) = project {
        // No chat to name them after, so the folder does.
        let git = match keep::place_of(path).await {
            Ok(place) => keep::shared_in(repo, &place.head).await,
            Err(_) => None,
        };
        let (from, to) = (path.to_owned(), repo.clone());
        let bring = tokio::task::spawn_blocking(move || {
            shared::plan(&from, &to, id, &git.unwrap_or_default())
        })
        .await??;
        shared::bring(&app.db, *project, repo, bring).await?;
    }
    keep::bury(common.as_deref(), path).await
}

/// One project's list of worktrees and the server's refs in it.
async fn lists(
    app: &App,
    memory: &mut Memory,
    root: &Path,
    project: Uuid,
    repo: &Path,
) -> Result<()> {
    let list = runner::list_worktrees(repo).await?;
    let missing: Vec<(Uuid, PathBuf)> = list
        .split('\0')
        .filter_map(|entry| entry.strip_prefix("worktree "))
        .map(PathBuf::from)
        .filter(|path| path.parent() == Some(root) && std::fs::symlink_metadata(path).is_err())
        .filter_map(|path| Some((own(path.file_name()?.to_str()?)?, path)))
        .collect();
    let refs: Vec<(String, bool, Uuid)> = keep::refs(repo)
        .await?
        .into_iter()
        .filter_map(|(name, chat, id)| Some((name, chat, own(&id)?)))
        .collect();
    if missing.is_empty() && refs.is_empty() {
        return Ok(());
    }
    let ids: Vec<Uuid> = missing
        .iter()
        .map(|m| m.0)
        .chain(refs.iter().map(|r| r.2))
        .collect();
    // Chats whose folder should be there, or that hold commits by a ref.
    let kept: HashSet<(Uuid, bool)> = sqlx::query_as(
        "SELECT c.id,s.tree IS NOT NULL AND s.restored_at IS NULL FROM conversations c
         LEFT JOIN worktree_states s ON s.conversation_id=c.id
         WHERE c.id=ANY($1) AND (s.restored_at IS NOT NULL OR s.conversation_id IS NULL OR s.tree IS NOT NULL)",
    )
    .bind(&ids)
    .fetch_all(&app.db)
    .await?
    .into_iter()
    .collect();
    for (id, path) in missing {
        if !kept.contains(&(id, false)) {
            let slot = slot(id);
            let _turn = slot.lock().await;
            if std::fs::symlink_metadata(&path).is_err() {
                keep::forget(repo, &path).await?;
            }
        }
    }
    for (name, chat, id) in refs {
        let done = if chat {
            !kept.contains(&(id, true)) && !held(&app.db, id).await?
        } else {
            sprint_done(app, memory, repo, project, id).await?
        };
        if done {
            keep::release(repo, &name).await?;
        }
    }
    Ok(())
}

async fn held(db: &PgPool, chat: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM worktree_states WHERE conversation_id=$1
            AND tree IS NOT NULL AND restored_at IS NULL)",
    )
    .bind(chat)
    .fetch_one(db)
    .await?)
}

/// Whether a sprint's local branch is needed no longer: the sprint is gone or
/// has ended with everything on the default branch.
async fn sprint_done(
    app: &App,
    memory: &mut Memory,
    repo: &Path,
    project: Uuid,
    run: Uuid,
) -> Result<bool> {
    let found: Option<(bool, bool, Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT r.status IN ('verified','failed','cancelled'),EXISTS(SELECT FROM pull_requests q
            LEFT JOIN merges g ON g.pull_request=q.id WHERE q.run_id=r.id
            AND (q.state='merged' OR g.state='merged')),{FROM},{TREE}
         FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$1 AND c.project_id=$2"
    ))
    .bind(run)
    .bind(project)
    .fetch_optional(&app.db)
    .await?;
    let Some((ended, merged, base, tree)) = found else {
        return Ok(true);
    };
    Ok(ended
        && (merged
            || memory
                .landed(repo, run, base.as_deref(), tree.as_deref())
                .await?
                .is_some()))
}

/// For tests on a scratch server: stop here while the state folder's
/// `hold-worktrees` names this moment, so a restart can cut it off.
async fn pause(app: &App, moment: &str) {
    static HOLD: LazyLock<bool> = LazyLock::new(|| {
        std::env::var_os("SF_SCRATCH_SERVER").is_some_and(|v| v == "1")
            && std::env::var_os("SF_TEST_HOLD_WORKTREES").is_some()
    });
    if !*HOLD {
        return;
    }
    let file = app.cfg.state.join("hold-worktrees");
    while std::fs::read_to_string(&file).is_ok_and(|text| text.trim() == moment) {
        let _ = std::fs::write(app.cfg.state.join("held-worktrees"), moment);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat() -> Facts {
        Facts {
            id: Uuid::nil(),
            project: Uuid::nil(),
            path: String::new(),
            gone: false,
            busy: false,
            waiting: false,
            idle: 60.0,
            restored: false,
            renewed: false,
            run: None,
            tree: None,
            whole_run: None,
            whole: None,
            whole_base: None,
            merged: false,
            merge_sha: None,
            following: false,
        }
    }

    #[test]
    fn a_worktree_goes_when_merged_or_quiet_and_never_in_use() {
        assert_eq!(chat().due(false), Due::No);
        assert_eq!(chat().due(true), Due::Merged);
        let quiet = Facts {
            idle: 7.0 * DAY,
            ..chat()
        };
        assert_eq!(quiet.due(false), Due::Quiet);
        for landed in [false, true] {
            // In use: never, however long.
            let busy = Facts {
                busy: true,
                ..quiet.clone()
            };
            assert_eq!(busy.due(landed), Due::No);
            // A question holds it for the week.
            let asks = Facts {
                waiting: true,
                ..chat()
            };
            assert_eq!(asks.due(landed), Due::No);
            let long = Facts {
                waiting: true,
                ..quiet.clone()
            };
            assert_ne!(long.due(landed), Due::No);
            // Put back for a turn just now.
            let back = Facts {
                restored: true,
                ..chat()
            };
            assert_eq!(back.due(landed), Due::No);
        }
        let following = Facts {
            following: true,
            ..chat()
        };
        assert_eq!(following.due(true), Due::No);
    }

    /// Over the limit the chat that was quiet longest loses its build folder.
    /// One with a turn, or with a program running in it, keeps it.
    #[tokio::test]
    async fn compiled_code_over_the_limit_goes_from_quiet_chats_first() -> Result<()> {
        use crate::{Config, connections::Access, test_db::Cluster};
        use clap::Parser;
        let Some(cluster) = Cluster::start() else {
            eprintln!("test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let state = tempfile::tempdir()?;
        let state = state.path().canonicalize()?;
        let app = App {
            cfg: Arc::new(Config::parse_from([
                "subfloord",
                "--state",
                state.to_str().unwrap(),
            ])),
            db: cluster.pool("postgres").await,
            events: tokio::sync::broadcast::channel(4).0,
            input: Arc::default(),
            permissions: watch::channel(()).0,
            markdown: Arc::default(),
            access: Arc::new(std::sync::RwLock::new(Access {
                owner: crate::auth::LOCAL.into(),
                host: None,
                port: None,
                operators: false,
            })),
            harness: Arc::default(),
        };
        sqlx::migrate!().run(&app.db).await?;
        let project: Uuid = sqlx::query_scalar(
            "WITH o AS (INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING),
                p AS (INSERT INTO projects(path,name,mode,dev,verify) VALUES('/p','p','small','Local','') RETURNING id,machine_id)
             INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM p RETURNING project_id",
        )
        .fetch_one(&app.db)
        .await?;
        let mut built = Vec::new();
        for (days, status) in [
            (1, "complete"),
            (3, "complete"),
            (5, "complete"),
            (6, "running"),
        ] {
            let chat: Uuid = sqlx::query_scalar(
                "WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role,updated_at)
                    VALUES($1,'local','x','DEV',now()-$2*interval '1 day') RETURNING id)
                 INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status,created_at)
                 SELECT id,'build','x','','',$3,now()-$2*interval '1 day' FROM c RETURNING conversation_id",
            )
            .bind(project)
            .bind(days)
            .bind(status)
            .fetch_one(&app.db)
            .await?;
            let tree = folder(&app).join(chat.to_string());
            std::fs::create_dir_all(&tree)?;
            runner::init_repo(&tree).await?;
            std::fs::write(tree.join(".gitignore"), "target\n")?;
            std::fs::write(tree.join("work"), "uncommitted")?;
            let target = tree.join("target");
            std::fs::create_dir(&target)?;
            std::fs::write(target.join("CACHEDIR.TAG"), "created by cargo")?;
            std::fs::write(target.join("object"), vec![1; 1 << 20])?;
            built.push(target);
        }
        let there = || built.iter().map(|t| t.exists()).collect::<Vec<_>>();
        assert_eq!(trim(&app, None, 1 << 30).await?, 0);
        // A terminal in the quietest one.
        let mut user = std::process::Command::new("/bin/sleep")
            .arg("60")
            .current_dir(&built[2])
            .spawn()?;
        let freed = trim(&app, None, 7 << 19).await;
        let (after, all) = (there(), trim(&app, Some(project), 0).await);
        user.kill()?;
        user.wait()?;
        assert!(freed? >= 1 << 20 && all? >= 1 << 20);
        assert_eq!(after, [true, false, true, true]);
        assert_eq!(there(), [false, false, true, true]);
        assert!(built.iter().all(|t| t.with_file_name("work").exists()));
        Ok(())
    }

    #[test]
    fn only_folders_named_like_a_chat_are_the_servers() {
        let id = "0b0c3b0e-6f5a-4a53-9d5a-7a0c2f3d4e5f";
        assert!(own(id).is_some());
        assert_eq!(keep::buried(&format!("{id}.gone")), Some(id));
        for name in [
            "notes",
            "0b0c3b0e6f5a4a539d5a7a0c2f3d4e5f",
            "0B0C3B0E-6F5A-4A53-9D5A-7A0C2F3D4E5F",
        ] {
            assert!(own(name).is_none());
        }
    }
}
