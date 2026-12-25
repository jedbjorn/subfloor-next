//! Whether a chat's work reached GitHub, for the icon beside its title: its
//! pull requests as the watcher last read them, and its latest work without
//! one. Read with every chat list, so nothing here asks GitHub, and what is
//! long to work out is worked out once.
use super::watch::secs;
use crate::{App, runner::follow};
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// Seconds the commits of a project's default branch are remembered.
const TREES: f64 = 15.0;

/// What the icon of one chat shows. The page turns it into a state.
#[derive(Default, Serialize)]
pub(crate) struct Git {
    /// Newest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pulls: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<Work>,
}

/// The chat's latest work that changed files and has no pull request.
#[derive(Clone, Serialize)]
pub(crate) struct Work {
    pub run: Uuid,
    /// `merged`: its files are on the default branch already. `approved`:
    /// ready for a pull request. `changed`: anything before that.
    pub stands: &'static str,
}

/// A pull request the host opened, as every list shows it: the facts of
/// `watch`, without what only its own page needs.
const PULL: &str = "jsonb_build_object(
    'number',p.number,'url','https://github.com/'||p.repository||'/pull/'||p.number,'run',p.run_id,
    'title',(SELECT left(split_part(b.message,E'\\n',1),256) FROM branch_commits b
        WHERE b.run_id=p.run_id ORDER BY b.position LIMIT 1),
    'state',p.state,'draft',p.draft,
    'reviewed',p.approved_tree IS NOT NULL AND p.approved_tree=p.pushed_tree,
    'head_moved',coalesce(p.observed_head,p.head_sha)<>p.head_sha,
    'checks',p.ci_checks||jsonb_build_object('state',CASE
        WHEN p.ci_head IS NOT DISTINCT FROM coalesce(p.observed_head,p.head_sha) THEN p.ci_state
        ELSE 'pending' END),
    'mergeable',p.mergeable_state,
    'problem',CASE WHEN p.state='open' AND p.failure_class IS NOT NULL THEN jsonb_build_object(
        'kind',p.failure_class,'since',run_ms(p.failure_since)) END)";

#[derive(sqlx::FromRow)]
struct Pull {
    chat: Uuid,
    project: Uuid,
    view: Value,
    state: String,
    /// GitHub can't be asked about it: access lost, no answer or no connection.
    unread: bool,
    tree: Option<String>,
    made: i64,
}

#[derive(sqlx::FromRow)]
struct Latest {
    chat: Uuid,
    project: Uuid,
    run: Uuid,
    status: String,
    made: i64,
    finished: Option<i64>,
    repository: Option<String>,
    receipt: Option<Value>,
}

/// By chat, for the caller's own chats among these. The rest have no entry.
pub(crate) async fn chats(
    app: &App,
    login: &str,
    chats: &[Uuid],
) -> sqlx::Result<HashMap<Uuid, Git>> {
    let mut found: HashMap<Uuid, Git> = HashMap::new();
    // A sprint's chat has the pull requests of its units too.
    let pulls: Vec<Pull> = sqlx::query_as(&format!(
        "SELECT x.chat,p.project_id AS project,{PULL} AS view,p.state,
            p.failure_class IS NOT NULL OR g.repository IS NULL AS unread,
            p.approved_tree AS tree,run_ms(r.created_at) AS made
         FROM pull_requests p JOIN runs r ON r.id=p.run_id
         LEFT JOIN runs s ON s.id=r.sprint_run
         JOIN conversations c ON c.id=r.conversation_id AND c.owner_login=$1
         CROSS JOIN LATERAL (SELECT DISTINCT chat FROM unnest(ARRAY[r.conversation_id,s.conversation_id]) t(chat)) x
         LEFT JOIN github_projects g ON g.project_id=p.project_id AND lower(g.repository)=lower(p.repository)
         WHERE p.project_id IN (SELECT project_id FROM conversations WHERE id=ANY($2)) AND x.chat=ANY($2)
         ORDER BY p.created_at DESC,p.number DESC LIMIT 2000"
    ))
    .bind(login)
    .bind(chats)
    .fetch_all(&app.db)
    .await?;
    for mut pull in pulls {
        let doubt = pull.state == "closed" || (pull.state == "open" && pull.unread);
        if doubt
            && let Some(tree) = &pull.tree
            && landed(app, pull.project, tree, pull.made).await
        {
            pull.view["state"] = json!("merged");
            pull.view["problem"] = Value::Null;
        }
        found.entry(pull.chat).or_default().pulls.push(pull.view);
    }
    let latest: Vec<Latest> = sqlx::query_as(
        "SELECT c.id AS chat,c.project_id AS project,w.id AS run,w.status,w.made,w.finished,
            g.repository,h.receipt
         FROM conversations c CROSS JOIN LATERAL (
             SELECT r.id,r.status,run_ms(r.created_at) AS made,run_ms(r.finished_at) AS finished
             FROM runs r WHERE r.conversation_id=c.id AND r.kind IN ('build','sprint')
               AND r.sprint_run IS NULL AND r.status NOT IN ('failed','cancelled')
               AND (r.diff<>'' OR (r.finished_at IS NULL AND r.delivery->'rounds' @> '[{\"has_patch\":true}]'))
             ORDER BY r.created_at DESC LIMIT 1) w
         LEFT JOIN github_projects g ON g.project_id=c.project_id AND g.repository<>''
         LEFT JOIN github_receipts h ON h.run_id=w.id AND h.project_id=c.project_id
         WHERE c.id=ANY($2) AND c.owner_login=$1
           AND NOT EXISTS(SELECT FROM pull_requests p WHERE p.run_id=w.id)",
    )
    .bind(login)
    .bind(chats)
    .fetch_all(&app.db)
    .await?;
    let known = facts(&app.db, &latest).await?;
    for work in latest {
        let fact = known.get(&work.run);
        let git = found.entry(work.chat).or_default();
        if let Some(repository) = &work.repository
            && let Some(view) = existing(&work, repository, fact)
        {
            git.pulls.insert(0, view);
            continue;
        }
        let approved = fact.is_some_and(|f| f.approved);
        let merged = match fact.and_then(|f| f.tree.as_deref()).filter(|_| approved) {
            Some(tree) => landed(app, work.project, tree, work.made).await,
            None => false,
        };
        git.work = Some(Work {
            run: work.run,
            stands: match (merged, approved) {
                (true, _) => "merged",
                (_, true) => "approved",
                _ => "changed",
            },
        });
    }
    Ok(found)
}

/// Work on a pull request the host did not open: one from Dependabot, or one
/// a person named in Review. It stands as their last check of it says.
fn existing(work: &Latest, repository: &str, fact: Option<&Fact>) -> Option<Value> {
    let receipt = work.receipt.as_ref();
    let number = receipt
        .and_then(|r| r["number"].as_i64())
        .or_else(|| fact.and_then(|f| f.number))?;
    let said = receipt.map_or(&Value::Null, |r| &r["result"]);
    let fresh = receipt.is_some_and(|r| r["stale"] != true);
    let state = said.as_str().filter(|s| matches!(*s, "merged" | "closed"));
    let failed = receipt.is_some_and(|r| {
        let list = r["checks"].as_array();
        list.is_some_and(|l| l.iter().any(|c| c["state"] == "failure"))
    });
    let ready = fresh && receipt.is_some_and(|r| r["ready"] == true);
    Some(json!({
        "number": number, "url": format!("https://github.com/{repository}/pull/{number}"),
        "run": work.run, "title": null, "state": state.unwrap_or("open"), "draft": said == "draft",
        "reviewed": fresh && said == "match", "head_moved": false,
        "checks": {"state": if failed { "red" } else if ready { "none" } else { "pending" },
            "total": 0, "done": 0, "failing": []},
        "mergeable": null, "problem": null,
    }))
}

// ------------------------------------------------------- what stays the same

/// What finished work ended with. It does not change, and finding it out
/// means reading the whole change.
#[derive(Clone, sqlx::FromRow)]
struct Fact {
    run: Uuid,
    approved: bool,
    tree: Option<String>,
    /// The existing pull request it reviewed.
    number: Option<i64>,
}

type Facts = HashMap<(Uuid, i64), Fact>;
static FACTS: LazyLock<Mutex<Facts>> = LazyLock::new(Mutex::default);

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn facts(db: &PgPool, latest: &[Latest]) -> sqlx::Result<HashMap<Uuid, Fact>> {
    let done = |w: &Latest| {
        let key = (w.run, w.finished?);
        (w.status == "verified").then_some(key)
    };
    let mut new: HashMap<Uuid, i64> = HashMap::new();
    let mut found = HashMap::new();
    {
        let known = lock(&FACTS);
        for key in latest.iter().filter_map(done) {
            match known.get(&key) {
                Some(fact) => drop(found.insert(key.0, fact.clone())),
                None => drop(new.insert(key.0, key.1)),
            }
        }
    }
    if new.is_empty() {
        return Ok(found);
    }
    let ids: Vec<Uuid> = new.keys().copied().collect();
    let read: Vec<Fact> = sqlx::query_as(
        "SELECT r.id AS run,git_handoff(r,c.project_id) AS approved,
            r.delivery#>>'{rounds,-1,tree}' AS tree,(r.delivery#>>'{bot_pr,number}')::bigint AS number
         FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=ANY($1)",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    let mut known = lock(&FACTS);
    if known.len() > 20_000 {
        known.clear();
    }
    for fact in read {
        if let Some(finished) = new.get(&fact.run) {
            known.insert((fact.run, *finished), fact.clone());
        }
        found.insert(fact.run, fact);
    }
    Ok(found)
}

// -------------------------------------------------------- merged outside the app

/// When each tree was last committed on the default branch, by its commits.
#[derive(Default)]
struct Trees {
    looked: Option<Instant>,
    heads: Vec<String>,
    /// Milliseconds.
    made: Arc<HashMap<String, i64>>,
}

static KNOWN: LazyLock<Mutex<HashMap<Uuid, Arc<tokio::sync::Mutex<Trees>>>>> =
    LazyLock::new(Mutex::default);

/// Whether the checkout's default branch has a commit with exactly these
/// files, made since the work began: an older one is where it went back to.
async fn landed(app: &App, project: Uuid, tree: &str, since: i64) -> bool {
    let slot = lock(&KNOWN).entry(project).or_default().clone();
    let mut trees = slot.lock().await;
    let old = Duration::from_secs_f64(secs(TREES));
    if trees.looked.is_none_or(|at| at.elapsed() >= old) {
        let path: sqlx::Result<String> =
            sqlx::query_scalar("SELECT path FROM projects WHERE id=$1")
                .bind(project)
                .fetch_one(&app.db)
                .await;
        if let Ok(path) = path {
            let read = read(Path::new(&path), &trees.heads);
            if let Ok(Ok(Some((heads, made)))) =
                tokio::time::timeout(Duration::from_secs(3), read).await
            {
                trees.heads = heads;
                trees.made = Arc::new(made);
            }
        }
        trees.looked = Some(Instant::now());
    }
    // Commit times are whole seconds.
    trees
        .made
        .get(tree)
        .is_some_and(|at| *at >= since / 1000 * 1000)
}

/// The branch's commits by tree, unless it is where it was.
async fn read(
    repo: &Path,
    before: &[String],
) -> anyhow::Result<Option<(Vec<String>, HashMap<String, i64>)>> {
    let heads = follow::default_heads(repo).await?;
    if heads == before {
        return Ok(None);
    }
    let made = follow::trees(repo, &heads).await?;
    Ok(Some((heads, made)))
}
