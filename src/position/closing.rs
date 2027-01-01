//! The hidden closing turn. Every decision is read from the database, so a
//! restart picks up where the server stopped. It takes no seat and no turn
//! of the project: in Solo mode each role's one turn is the person's.
use super::{Position, TASK};
use crate::{
    App,
    compaction::{cache_minutes, idle_minutes},
    marks::Grant,
    records, research,
    runner::{self, Job},
    scheduler,
    vault::detect,
};
use anyhow::{Context, Result};
use std::time::Duration;
use tokio::{
    sync::{mpsc, watch},
    task::JoinSet,
};
use uuid::Uuid;

/// A closing turn may take this long. The new chat waits far less.
const TIME_LIMIT: Duration = Duration::from_secs(120);
/// Closing turns at once.
const AT_ONCE: i64 = 3;
/// A quiet chat writes its note this many minutes before its idle
/// compaction, so the note is written from the whole session.
const AHEAD: i64 = 3;

/// The person's last chat with this specific agent. Only a turn the person
/// wrote can make a chat a predecessor. Wakes, units and a later simultaneous
/// submission must not change the destination while a new chat is queued.
pub(super) async fn last(
    app: &App,
    project: Uuid,
    login: &str,
    role: &str,
    besides: Option<Uuid>,
    lane: Option<i32>,
) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "SELECT c.id FROM conversations c
         JOIN LATERAL (
           SELECT r.created_at FROM runs r WHERE r.conversation_id=c.id
             AND r.role_message IS NULL AND r.sprint_run IS NULL AND r.job_parent IS NULL AND r.release_news IS NULL AND r.live_drive IS NULL
             AND ($4::uuid IS NULL OR r.created_at < (
                SELECT created_at FROM runs WHERE conversation_id=$4 ORDER BY created_at,id LIMIT 1))
           ORDER BY r.created_at DESC,r.id DESC LIMIT 1
         ) person ON true
         WHERE c.project_id=$1 AND c.owner_login=$2 AND c.role=$3 AND c.id IS DISTINCT FROM $4
           AND (c.role='ADM' OR c.lane=CASE WHEN $4 IS NOT NULL THEN (
               SELECT lane FROM conversations WHERE id=$4) ELSE coalesce($5,1) END)
         ORDER BY person.created_at DESC,c.id LIMIT 1"
    )
    .bind(project)
    .bind(login)
    .bind(role)
    .bind(besides)
    .bind(lane)
    .fetch_optional(&app.db)
    .await
}

/// A chat's latest turn, and the latest one whose session can be resumed. A
/// live drive is neither: its session is REV's.
const LATEST: &str = "JOIN LATERAL (
        SELECT r.id FROM runs r WHERE r.conversation_id=c.id AND r.live_drive IS NULL ORDER BY r.created_at DESC,r.id DESC LIMIT 1
    ) r ON true";
const RESUMABLE: &str = "t.conversation_id=c.id AND t.live_drive IS NULL AND t.session_id IS NOT NULL AND t.answer<>''
    AND t.status IN ('complete','verified','blocked','failed') AND t.kind IN ('ask','build','sprint')";
const BUSY: &str =
    "EXISTS(SELECT FROM runs a WHERE a.conversation_id=c.id AND a.status IN ('queued','running'))";
/// The note covers the chat's latest turn.
const WRITTEN: &str = "EXISTS(SELECT FROM current_states s JOIN members m ON m.grant_id=s.grant_id
        AND m.project_id=c.project_id AND m.login=c.owner_login
    WHERE s.conversation_id=c.id AND s.run_id=r.id)";

/// Where a chat stopped, and when that was written.
#[derive(sqlx::FromRow)]
pub(super) struct Note {
    pub body: String,
    pub at: String,
    pub records: sqlx::types::Json<Vec<super::Pointer>>,
}

/// The note of a chat, when it covers its latest turn.
pub(super) async fn current(app: &App, chat: Uuid) -> sqlx::Result<Option<Note>> {
    sqlx::query_as(&format!(
        "SELECT s.body,to_char(s.written_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') AS at,s.records
         FROM conversations c {LATEST} JOIN current_states s ON s.conversation_id=c.id AND s.run_id=r.id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login AND m.grant_id=s.grant_id
         WHERE c.id=$1"
    ))
    .bind(chat)
    .fetch_optional(&app.db)
    .await
}

/// Whether the chat's note is still being written, or will be.
pub(super) async fn pending(app: &App, chat: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM chat_closings WHERE conversation_id=$1 AND status IN ('queued','running'))",
    )
    .bind(chat)
    .fetch_one(&app.db)
    .await
}

pub(super) async fn busy(app: &App, chat: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(&format!("SELECT {BUSY} FROM conversations c WHERE c.id=$1"))
        .bind(chat)
        .fetch_one(&app.db)
        .await
}

/// Close this chat out, unless its note is current, one is on its way or it
/// has been tried since the chat's latest turn. A chat at work closes out
/// when it is done.
pub(super) async fn request(app: &App, chat: Uuid) -> sqlx::Result<()> {
    let queued = sqlx::query(&format!(
        "INSERT INTO chat_closings(conversation_id,cause,run_id)
         SELECT c.id,'new',r.id FROM conversations c {LATEST}
         WHERE c.id=$1 AND c.project_id IS NOT NULL AND NOT {WRITTEN}
           AND ({BUSY} OR EXISTS(SELECT FROM runs t WHERE {RESUMABLE}))
           AND NOT EXISTS(SELECT FROM chat_closings k WHERE k.conversation_id=c.id AND k.run_id=r.id
               AND k.cause='new' AND k.status IN ('done','failed','skipped'))
         ON CONFLICT DO NOTHING"
    ))
    .bind(chat)
    .execute(&app.db)
    .await?;
    if queued.rows_affected() > 0 {
        scheduler::wake();
    }
    Ok(())
}

/// Queue the notes of chats that went quiet: each person's last chat with a
/// agent, shortly before its prompt cache expires.
async fn quiet(app: &App) -> sqlx::Result<()> {
    let from = |provider| idle_minutes(provider).unwrap_or_default() - AHEAD;
    let until = |provider| cache_minutes(provider).unwrap_or_default();
    sqlx::query(&format!(
        "INSERT INTO chat_closings(conversation_id,cause,run_id)
         SELECT c.id,'idle',r.id FROM chat_context x JOIN conversations c ON c.id=x.conversation_id {LATEST}
         WHERE x.provider IN ('claude','codex') AND c.project_id IS NOT NULL
           AND x.model_activity_at <= now()-make_interval(mins => CASE x.provider WHEN 'claude' THEN $1 ELSE $2 END)
           AND x.model_activity_at > now()-make_interval(mins => CASE x.provider WHEN 'claude' THEN $3 ELSE $4 END)
           AND EXISTS(SELECT FROM runs t WHERE t.id=r.id AND t.provider=x.provider AND {RESUMABLE})
           AND NOT {WRITTEN}
           AND NOT EXISTS(SELECT FROM chat_closings k WHERE k.conversation_id=c.id AND k.run_id=r.id)
           AND NOT EXISTS(SELECT FROM conversations n WHERE n.project_id=c.project_id AND n.owner_login=c.owner_login
               AND n.role=c.role AND n.lane IS NOT DISTINCT FROM c.lane AND n.updated_at>c.updated_at AND EXISTS(SELECT FROM runs w WHERE w.conversation_id=n.id
                   AND w.role_message IS NULL AND w.sprint_run IS NULL AND w.job_parent IS NULL AND w.release_news IS NULL))
           AND EXISTS(SELECT FROM runs w WHERE w.conversation_id=c.id
               AND w.role_message IS NULL AND w.sprint_run IS NULL AND w.job_parent IS NULL AND w.release_news IS NULL)
         ON CONFLICT DO NOTHING"
    ))
    .bind(from("claude") as i32)
    .bind(from("codex") as i32)
    .bind(until("claude") as i32)
    .bind(until("codex") as i32)
    .execute(&app.db)
    .await?;
    Ok(())
}

/// Start the closing turns that can run now, once a `minute` with those of
/// quiet chats. Called by the scheduler loop. Whether one waits for room.
pub(crate) async fn pass(
    app: &App,
    tasks: &mut JoinSet<()>,
    shutdown: &watch::Receiver<bool>,
    minute: bool,
) -> sqlx::Result<bool> {
    if minute {
        quiet(app).await?;
    }
    let waiting = sqlx::query_as::<_, (Uuid, bool)>(&format!(
        "SELECT k.id,k.cause='idle' FROM chat_closings k JOIN conversations c ON c.id=k.conversation_id
         LEFT JOIN LATERAL (SELECT t.provider FROM runs t WHERE {RESUMABLE}
             ORDER BY t.created_at DESC,t.id DESC LIMIT 1) t ON $2
         WHERE k.status='queued' AND NOT {BUSY}
           AND t.provider IS DISTINCT FROM 'opencode'
         ORDER BY k.cause='idle',k.created_at,k.id LIMIT $1"
    ))
    .bind(AT_ONCE)
    .bind(crate::vault::closed().await)
    .fetch_all(&app.db)
    .await?;
    for (id, idle) in waiting {
        if *shutdown.borrow() || !scheduler::closing_room(idle) {
            return Ok(true);
        }
        // Never beside a turn or a compaction of the same session.
        let claimed = sqlx::query(&format!(
            "UPDATE chat_closings k SET status='running',started_at=now(),run_id=r.id
             FROM conversations c {LATEST}
             WHERE k.id=$1 AND k.status='queued' AND c.id=k.conversation_id AND NOT {BUSY}
               AND NOT EXISTS(SELECT FROM chat_compactions p WHERE p.conversation_id=c.id AND p.status='running')
               AND (SELECT count(*) FROM chat_closings o WHERE o.status='running')<$2"
        ))
        .bind(id)
        .bind(AT_ONCE)
        .execute(&app.db)
        .await?;
        if claimed.rows_affected() == 0 {
            continue;
        }
        let (app, stop) = (app.clone(), shutdown.clone());
        tasks.spawn(async move {
            execute(&app, id, stop).await;
            scheduler::wake();
        });
    }
    Ok(false)
}

/// After a restart a cut-off closing turn runs again. One that keeps taking
/// the server down ends as one that failed does.
pub(crate) async fn recover(app: &App) -> sqlx::Result<()> {
    let cut = sqlx::query_as::<_, (Uuid, bool)>(
        "UPDATE chat_closings k SET crashes=n.crashes,started_at=NULL,status='queued'
         FROM (SELECT x.id,a.* FROM chat_closings x,after_restart(x.crashes,x.started_at,false) a
            WHERE x.status='running') n
         WHERE n.id=k.id RETURNING k.id,n.verdict='stopped'",
    )
    .fetch_all(&app.db)
    .await?;
    for (id, stopped) in cut {
        if stopped {
            let why = "The server went down three times in a row during this turn.";
            settle(app, id, "failed", why).await?;
        }
    }
    Ok(())
}

async fn execute(app: &App, id: Uuid, mut stop: watch::Receiver<bool>) {
    let turn = stop.clone();
    // On the heap: a harness run is a large future (`jobs::started`).
    let work = Box::pin(attempt(app, id, turn));
    let ended = tokio::select! {
        biased;
        // It runs again after the restart.
        _ = stop.wait_for(|s| *s) => return,
        ended = work => ended,
    };
    let settled = match ended {
        Ok(()) => Ok(()),
        // The stop can reach the turn first.
        Err(_) if *stop.borrow() => return,
        Err(error) => {
            // For the logs of this table only: nobody is shown it.
            let text = crate::vault::scrub::scrub_owned(format!("{error:#}").replace('\0', ""));
            settle(app, id, "failed", &text).await
        }
    };
    if let Err(error) = settled {
        eprintln!("Could not record closing turn {id}: {error}");
    }
}

/// It did not end well. Without a note the new chat goes on with the live
/// facts. One it had marked by then is saved and still given.
async fn settle(app: &App, id: Uuid, status: &str, detail: &str) -> sqlx::Result<()> {
    sqlx::query(
        "WITH ended AS (
            UPDATE chat_closings SET status=$2,detail=left($3,300),finished_at=now()
            WHERE id=$1 AND status IN ('queued','running') RETURNING conversation_id,run_id
         ) DELETE FROM chat_openings WHERE previous IN (SELECT conversation_id FROM ended e
            WHERE NOT EXISTS(SELECT FROM current_states s
                WHERE s.conversation_id=e.conversation_id AND s.run_id=e.run_id))",
    )
    .bind(id)
    .bind(status)
    .bind(detail)
    .execute(&app.db)
    .await?;
    Ok(())
}

/// The chat and the turn whose session closes out.
#[derive(sqlx::FromRow)]
struct Chat {
    conversation_id: Uuid,
    project_id: Uuid,
    owner_login: String,
    role: String,
    path: String,
    /// The turn whose session is resumed, and what it was launched with.
    run: Uuid,
    session: Uuid,
    provider: String,
    model: Option<String>,
    effort: Option<String>,
    kind: String,
    feature_id: Option<Uuid>,
    helpers: Option<sqlx::types::Json<Vec<crate::helpers::Choice>>>,
    /// Its turns are offered `sf_question`, so it stays listed.
    questions: bool,
}

async fn attempt(app: &App, id: Uuid, stop: watch::Receiver<bool>) -> Result<()> {
    let chat = sqlx::query_as::<_, Chat>(&format!(
        "SELECT c.id AS conversation_id,c.project_id,c.owner_login,c.role,p.path,
            t.id AS run,t.session_id AS session,t.provider,t.model,t.effort,t.kind,t.feature_id,
            t.mixed_helpers->'choices' AS helpers,
            coalesce(t.delivery->>'yolo','')<>'true'
                AND NOT EXISTS(SELECT FROM maintenance_attempts WHERE run_id=t.id) AS questions
         FROM chat_closings k JOIN conversations c ON c.id=k.conversation_id
         JOIN projects p ON p.id=c.project_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         JOIN LATERAL (SELECT t.* FROM runs t WHERE {RESUMABLE}
            ORDER BY t.created_at DESC,t.id DESC LIMIT 1) t ON true
         WHERE k.id=$1 AND k.status='running'"
    ))
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let Some(chat) = chat else {
        settle(app, id, "skipped", "The chat has no session to close out.").await?;
        return Ok(());
    };
    let marks = Grant::closing(app, id)
        .may(Position::default(), "chat")
        .await?;
    let job = job(app, &chat, marks.clone()).await?;
    let (progress, _) = mpsc::channel(1);
    let done = {
        // An update of this CLI waits until the note is written.
        let _cli = scheduler::cli(&chat.provider).read().await;
        detect::within(
            detect::Scope::run(chat.run),
            runner::run(
                &job,
                runner::Phase::Direct,
                progress,
                Default::default(),
                stop,
            ),
        )
        .await?
    };
    let position = marks.read::<Position>().await?;
    position.note.context("It marked no position")?;
    let [input, cached, cache_write, output] = done.telemetry.spent();
    // The note itself was saved when it was marked.
    sqlx::query(
        "UPDATE chat_closings SET status='done',finished_at=now(),input_tokens=$2,cached_input_tokens=$3,
            cache_write_input_tokens=$4,output_tokens=$5
         WHERE id=$1 AND status='running'",
    )
    .bind(id)
    .bind(input)
    .bind(cached)
    .bind(cache_write)
    .bind(output)
    .execute(&app.db)
    .await?;
    Ok(())
}

/// The chat's own turn once more, as its harness knows it: the same model,
/// effort, folder and tools, so the prompt cache is read. What it may do is
/// taken away in the runner (`Job::closing`).
async fn job(app: &App, chat: &Chat, marks: Grant) -> Result<Job> {
    let login = &chat.owner_login;
    crate::worktrees::open(app, chat.conversation_id).await?;
    let tree = app
        .cfg
        .state
        .join("worktrees")
        .join(chat.conversation_id.to_string());
    let opencode = if chat.provider == "opencode" {
        let launch = runner::opencode::Launch::new(
            app,
            login,
            Some(chat.project_id),
            chat.model.as_deref(),
            Some(TIME_LIMIT),
        );
        Some(launch.await?)
    } else {
        None
    };
    let machines = crate::environments::broker::Grant::new(
        app,
        login,
        chat.project_id,
        chat.conversation_id,
        chat.run,
        &chat.role,
        &chat.kind,
    );
    let lead = crate::models::Lead {
        provider: chat.provider.clone(),
        model: chat.model.clone(),
        effort: chat.effort.clone(),
    };
    let mut job = Job {
        closing: true,
        mixed: Some(crate::helpers::Grant {
            app: app.clone(),
            login: login.clone(),
            run: chat.run,
            project: chat.project_id,
            conversation: chat.conversation_id,
            choices: chat
                .helpers
                .as_ref()
                .map(|choices| choices.0.clone())
                .unwrap_or_default(),
            phase: "lead",
        }),
        marks: Some(marks),
        profile: crate::connections::profile(app, login)
            .await
            .context("Connections unavailable")?,
        repo: chat.path.clone().into(),
        worktree: tree,
        session: Some(chat.session),
        opencode,
        timeout: Some(TIME_LIMIT),
        lead_research: research::tool::eligible(&chat.role, &chat.kind).then(|| {
            research::tool::Grant::new(
                app,
                login,
                chat.run,
                chat.conversation_id,
                Some(chat.project_id),
            )
        }),
        records: Some(records::Grant::new(
            app,
            login,
            chat.project_id,
            chat.run,
            &chat.role,
            chat.feature_id,
        )),
        machines: machines.await?,
        browser: crate::operator_browser::Grant::new(
            login,
            chat.project_id,
            chat.conversation_id,
            chat.run,
        ),
        questions: chat.questions.then(|| {
            crate::questions::Grant::new(
                app,
                login,
                Some(chat.project_id),
                chat.conversation_id,
                chat.run,
                &chat.role,
            )
        }),
        commands: crate::commands::effective(&app.db, Some(chat.project_id), false)
            .await?
            .mode,
        ..Job::bare(
            (&app.cfg.codex, &app.cfg.claude),
            &chat.kind,
            &lead,
            TASK.into(),
        )
    };
    // The same text in the system slot as every turn of the chat.
    job.hold(
        crate::rules::seat(&chat.role, &chat.kind)
            .map(|seat| crate::rules::Rules::new(app, chat.project_id, seat)),
    );
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_note_that_takes_the_server_down_is_left_out() -> sqlx::Result<()> {
        let Some(cluster) = crate::test_db::Cluster::start() else {
            eprintln!("closing test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await?;
        sqlx::raw_sql(
            "INSERT INTO projects(path,name,mode,dev,verify) VALUES ('/nowhere','one','small','Local','');
             INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
             INSERT INTO operators(login) VALUES ('tester');
             INSERT INTO members(project_id,login,role) SELECT id,'tester','admin' FROM projects;
             INSERT INTO conversations(project_id,owner_login,role,title)
                SELECT id,'tester','DEV',title FROM projects,(VALUES ('old'),('new')) t(title);
             INSERT INTO chat_closings(conversation_id,cause) SELECT id,'new' FROM conversations WHERE title='old';
             INSERT INTO chat_openings(conversation_id,previous)
                SELECT n.id,o.id FROM conversations n,conversations o WHERE n.title='new' AND o.title='old';",
        )
        .execute(&db)
        .await?;
        let app = crate::test_db::app(db.clone());
        let mut seen = Vec::new();
        for clean in [false, true, false, false] {
            sqlx::query("UPDATE chat_closings SET status='running',started_at=now()")
                .execute(&db)
                .await?;
            crate::resume::alive(&db, clean).await?;
            recover(&app).await?;
            seen.push(
                sqlx::query_as::<_, (String, i32, i64)>(
                    "SELECT status,crashes,(SELECT count(*) FROM chat_openings) FROM chat_closings",
                )
                .fetch_one(&db)
                .await?,
            );
        }
        let queued = |crashes| ("queued".to_owned(), crashes, 1);
        assert_eq!(
            seen,
            [queued(1), queued(1), queued(2), ("failed".into(), 3, 0)]
        );
        Ok(())
    }
}
