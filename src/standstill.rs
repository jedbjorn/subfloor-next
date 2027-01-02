//! Durable questions from host loops. The caller owns the work transaction:
//! lock the run first, then take its answer and commit the effect together.
//! An unsuccessful effect can raise a fresh card in that same transaction.
//! No turn or seat is reserved while the card is open.
#![allow(dead_code)] // Producers land separately, starting with the sprint worker.

use crate::{Api, App, auth::Operator, bad, conflict, github::watch::secs};
use anyhow::{Result, ensure};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

// Use secs(limit) when comparing elapsed seconds, just like the PR watcher.
// The only clock override is on a scratch server.
pub(crate) const HOST_FAILURES: usize = 10;
pub(crate) const MERGE_WAIT: f64 = 3600.;
pub(crate) const CHAT_STALL: f64 = 1800.;
pub(crate) const STEP_STALL: f64 = 3600.;
pub(crate) const UPDATE_HOLD: f64 = 1800.;
pub(crate) const RELEASE_BOX: f64 = 900.;
pub(crate) const RELEASE_SPRINT: f64 = 86400.;

type Tx<'a> = Transaction<'a, Postgres>;

pub(crate) struct Kind {
    pub name: &'static str,
    // Go on, go on without it, stop. A missing place stays empty.
    buttons: [Option<&'static str>; 3],
    wait: Option<f64>,
}

pub(crate) const STOPPED_UNIT: Kind = Kind {
    name: "stopped_unit",
    buttons: [
        Some("Go on with unit {unit}"),
        Some("Leave it out"),
        Some("Stop the sprint"),
    ],
    wait: None,
};
pub(crate) const HOST_FAILURE: Kind = Kind {
    name: "host_failure",
    buttons: [Some("Try again"), None, Some("Stop")],
    wait: None,
};
pub(crate) const MERGING: Kind = Kind {
    name: "merging_wait",
    buttons: [Some("Try again"), None, Some("Stop waiting")],
    wait: None,
};
pub(crate) const CHAT: Kind = Kind {
    name: "chat_stall",
    buttons: [Some("Keep waiting"), None, Some("Stop")],
    wait: Some(CHAT_STALL),
};
/// Jobs and the turns they wake went round in a circle (`background::worker`).
/// The chat's next turn closes it.
pub(crate) const FOLLOW_UPS: Kind = Kind {
    name: "job_follow_ups",
    buttons: [None, None, Some("Set aside")],
    wait: None,
};

pub(crate) struct Card<'a> {
    kind: &'a Kind,
    what: &'a str,
    why: &'a str,
    meanwhile: &'a str,
    buttons: [Option<String>; 3],
    since_ms: Option<i64>,
    passes_after: Option<f64>,
    step: Option<Uuid>,
}

impl Kind {
    pub(crate) fn card<'a>(&'a self, what: &'a str, why: &'a str, meanwhile: &'a str) -> Card<'a> {
        Card {
            kind: self,
            what,
            why,
            meanwhile,
            buttons: self.buttons.map(|b| b.map(str::to_owned)),
            since_ms: None,
            passes_after: None,
            step: None,
        }
    }
}

impl Card<'_> {
    pub(crate) fn at_step(mut self, step: Option<Uuid>) -> Self {
        self.step = step;
        self
    }

    pub(crate) fn unit(mut self, number: i32, leave_out: bool, ended_ms: Option<i64>) -> Self {
        self.since_ms = ended_ms;
        self.buttons[0] = self.buttons[0]
            .as_ref()
            .map(|b| b.replace("{unit}", &number.to_string()));
        if !leave_out {
            self.buttons[1] = None;
        }
        self
    }

    pub(crate) fn passes_after(mut self, seconds: f64) -> Self {
        self.buttons = [None, None, None];
        self.passes_after = Some(seconds);
        self
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            [self.what, self.why, self.meanwhile]
                .iter()
                .all(|s| !s.trim().is_empty()),
            "Say what stopped, why and what waits."
        );
        ensure!(
            self.buttons
                .iter()
                .flatten()
                .all(|b| !b.trim().is_empty() && !b.contains("{unit}")),
            "Name every action."
        );
        ensure!(
            self.buttons.iter().any(Option::is_some) != self.passes_after.is_some()
                && self.passes_after.is_none_or(|s| s.is_finite() && s > 0.),
            "Offer an action or say when the wait ends."
        );
        Ok(())
    }
}

/// Raise or refresh the run's card. Don't reopen over an unconsumed decision
/// or during the interval the person explicitly asked to wait.
pub(crate) async fn raise(tx: &mut Tx<'_>, run: Uuid, card: Card<'_>) -> Result<Option<Uuid>> {
    card.validate()?;
    let (project, login, href, progress) = sqlx::query_as::<_, (Uuid, String, String, String)>(
        "SELECT c.project_id,c.owner_login,'?project='||c.project_id||
            CASE WHEN r.kind='ask' THEN '&conversation='||c.id||'&turn=' ELSE '&review=' END||r.id,
            r.progress FROM runs r JOIN conversations c ON c.id=r.conversation_id
         WHERE r.id=$1 FOR UPDATE OF r",
    )
    .bind(run)
    .fetch_one(&mut **tx)
    .await?;
    let [go, skip, stop] = card.buttons;
    let raised = sqlx::query_as::<_, (Uuid,String)>(
        "INSERT INTO standstills AS s
            (subject,kind,run_id,project_id,owner_login,audience,href,previous_progress,
             what,why,meanwhile,go_label,skip_label,stop_label,wait_seconds,passes_at,since,step_id)
         SELECT $1,$2,$1,$3,$4,'personal',$5,$6,$7,$8,$9,$10,$11,$12,$13,
             now()+$14::float8*interval '1 second',coalesce(to_timestamp($15::bigint/1000.0),clock_timestamp()),$16
         WHERE NOT coalesce((SELECT applied_at IS NULL OR
                     (answer='go' AND answered_at+wait_seconds*interval '1 second'>now())
             FROM standstills WHERE subject=$1 AND kind=$2 AND state='answered'
             ORDER BY answered_at DESC LIMIT 1), false)
         ON CONFLICT(subject,kind) WHERE state='open' DO UPDATE SET
             what=excluded.what,why=excluded.why,meanwhile=excluded.meanwhile,
             go_label=excluded.go_label,skip_label=excluded.skip_label,stop_label=excluded.stop_label,
             wait_seconds=excluded.wait_seconds,passes_at=CASE WHEN excluded.passes_at IS NOT NULL
                 THEN coalesce(s.passes_at,excluded.passes_at) END
         RETURNING id,standstill_line(s)")
        .bind(run).bind(card.kind.name).bind(project).bind(login).bind(href).bind(progress)
        .bind(card.what).bind(card.why).bind(card.meanwhile).bind(go).bind(skip).bind(stop)
        .bind(card.kind.wait.filter(|_|card.passes_after.is_none()).map(secs))
        .bind(card.passes_after.map(secs)).bind(card.since_ms).bind(card.step).fetch_optional(&mut **tx).await?;
    let Some((id, line)) = raised else {
        return Ok(None);
    };
    // Keep a stopped step's reason and a quiet turn's elapsed time in the chat.
    sqlx::query(
        "UPDATE runs SET progress=$2 WHERE id=$1 AND progress<>$2
                    AND $3<>'chat_stall' AND (status<>'blocked' OR $3<>'host_failure')",
    )
    .bind(run)
    .bind(line)
    .bind(card.kind.name)
    .execute(&mut **tx)
    .await?;
    Ok(Some(id))
}

/// Only undo our own line. A new progress report from the loop wins.
async fn restore(tx: &mut Tx<'_>, id: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE runs r SET progress=s.previous_progress FROM standstills s
        WHERE s.id=$1 AND r.id=s.run_id AND s.previous_progress IS NOT NULL
          AND r.progress=standstill_line(s)",
    )
    .bind(id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn close(tx: &mut Tx<'_>, subject: Uuid, kind: &Kind) -> sqlx::Result<()> {
    let closed = sqlx::query_scalar(
        "UPDATE standstills SET state='closed'
        WHERE subject=$1 AND kind=$2 AND state='open' RETURNING id",
    )
    .bind(subject)
    .bind(kind.name)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(id) = closed {
        restore(tx, id).await?;
    }
    Ok(())
}

pub(crate) async fn open(tx: &mut Tx<'_>, subject: Uuid, kind: &Kind) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM standstills WHERE subject=$1 AND kind=$2 AND state='open')",
    )
    .bind(subject)
    .bind(kind.name)
    .fetch_one(&mut **tx)
    .await
}

/// Roll back with the work if interrupted; a committed answer never runs twice.
pub(crate) async fn take(
    tx: &mut Tx<'_>,
    subject: Uuid,
    kind: &Kind,
) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar(
        "UPDATE standstills SET applied_at=clock_timestamp()
        WHERE subject=$1 AND kind=$2 AND state='answered' AND applied_at IS NULL RETURNING answer",
    )
    .bind(subject)
    .bind(kind.name)
    .fetch_optional(&mut **tx)
    .await
}

pub(crate) async fn list(db: &PgPool, login: &str) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(
        "SELECT jsonb_strip_nulls(jsonb_build_object(
        'id',s.id,'kind',s.kind,'href',s.href,'since',s.since,'what',standstill_line(s),
        'why',s.why,'meanwhile',s.meanwhile,'passes_at',s.passes_at,
        'buttons',jsonb_build_object('go',go_label,'skip',skip_label,'stop',stop_label)))
        FROM standstill_readers a JOIN standstills s ON s.id=a.id
        WHERE a.login=$1 AND a.state='open' AND s.state='open' ORDER BY s.since,s.id",
    )
    .bind(login)
    .fetch_all(db)
    .await
}

#[derive(Deserialize)]
pub(crate) struct Answer {
    choice: String,
}

pub(crate) async fn answer(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    Json(answer): Json<Answer>,
) -> Api {
    match settle(&app.db, id, &login, &answer.choice).await? {
        Some(QuietStop::Step(step)) => crate::scheduler::interrupt(step),
        Some(QuietStop::Turn(run)) => crate::api::cancel_run(&app, &login, run).await?,
        None => {}
    }
    app.changed_in(crate::changes::What::about(crate::changes::About::Work));
    crate::conductor::parallel::wake();
    crate::scheduler::wake();
    Ok(Json(json!({"ok":true})))
}

enum QuietStop {
    Step(Uuid),
    Turn(Uuid),
}

async fn settle(db: &PgPool, id: Uuid, login: &str, choice: &str) -> Api<Option<QuietStop>> {
    let mut tx = db.begin().await?;
    // Same lock order as the worker: envelope, then decision.
    sqlx::query(
        "SELECT FROM runs WHERE id=(SELECT run_id FROM standstills WHERE id=$1) FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (open, offered) = sqlx::query_as::<_, (bool, bool)>(
        "WITH card AS (
            SELECT s.id,s.state='open' AS open,CASE $3 WHEN 'go' THEN go_label
                WHEN 'skip' THEN skip_label WHEN 'stop' THEN stop_label END IS NOT NULL AS offered
            FROM standstills s JOIN standstill_readers a ON a.id=s.id
            WHERE s.id=$1 AND a.login=$2 FOR UPDATE OF s
         ), saved AS (
            UPDATE standstills s SET state='answered',answer=$3,answered_by=$2,
                answered_at=clock_timestamp(),applied_at=CASE WHEN ($3='go' AND wait_seconds IS NOT NULL)
                    OR ($3='stop' AND s.kind='chat_stall')
                    THEN clock_timestamp() END
            FROM card WHERE s.id=card.id AND card.open AND card.offered
         )
         SELECT open,offered FROM card",
    )
    .bind(id)
    .bind(login)
    .bind(choice)
    .fetch_one(&mut *tx)
    .await?;
    if !open {
        return Err(conflict("This question is already settled."));
    }
    if !offered {
        return Err(bad("Choose one of the actions shown."));
    }
    restore(&mut tx, id).await?;
    let stop = if choice == "stop" {
        let step = sqlx::query_scalar(
            "UPDATE runs r SET cancel_requested=true
             FROM standstills s JOIN runs e ON e.id=s.run_id
             WHERE s.id=$1 AND s.kind='chat_stall' AND e.conducted AND NOT e.cancel_requested
               AND r.id=s.step_id AND r.parent_run=e.id AND r.status='running' AND r.started_at<=s.since
             RETURNING r.id",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(step) = step {
            Some(QuietStop::Step(step))
        } else {
            sqlx::query_scalar(
                "SELECT r.id FROM standstills s JOIN runs r ON r.id=s.run_id
                 WHERE s.id=$1 AND s.kind='chat_stall' AND NOT r.conducted
                    AND r.status='running' AND r.started_at<=s.since",
            )
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .map(QuietStop::Turn)
        }
    } else {
        None
    };
    tx.commit().await?;
    Ok(stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db::Cluster;

    fn example(kind: &Kind) -> Card<'_> {
        kind.card(
            "Work stopped",
            "The disk filled up.",
            "Other projects continue.",
        )
        .unit(2, true, None)
    }

    #[test]
    fn every_kind_needs_words_and_a_way_out() {
        for kind in [&STOPPED_UNIT, &HOST_FAILURE, &CHAT, &FOLLOW_UPS] {
            example(kind).validate().unwrap();
            let mut card = example(kind);
            card.what = "";
            assert!(card.validate().is_err());
            let mut card = example(kind);
            card.why = "\t";
            assert!(card.validate().is_err());
            let mut card = example(kind);
            card.meanwhile = " ";
            assert!(card.validate().is_err());
            let mut card = example(kind);
            card.buttons = [None, None, None];
            assert!(card.validate().is_err());
            card.passes_after(1.).validate().unwrap();
        }
    }

    #[tokio::test]
    async fn one_card_first_answer_and_restart() -> Result<()> {
        let Some(cluster) = Cluster::start() else {
            eprintln!("standstill test skipped: PostgreSQL server tools are not installed");
            return Ok(());
        };
        let db = cluster.pool("postgres").await;
        sqlx::migrate!().run(&db).await?;
        sqlx::raw_sql("INSERT INTO projects(path,name,mode,dev,verify) VALUES ('/sample','Sample','small','Local','');
            INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM projects;
            INSERT INTO operators(login) VALUES ('tester'),('other');
            INSERT INTO members(project_id,login,role) SELECT id,'tester','user' FROM projects;
            INSERT INTO members(project_id,login,role) SELECT id,'other','admin' FROM projects;
            INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'tester','Sample','DEV' FROM projects;
            INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status) SELECT id,'sprint','Sample','Local','','running' FROM conversations;")
            .execute(&db).await?;
        let run: Uuid = sqlx::query_scalar("SELECT id FROM runs")
            .fetch_one(&db)
            .await?;
        let mut tx = db.begin().await?;
        assert!(
            raise(&mut tx, run, HOST_FAILURE.card("", "why", "meanwhile"))
                .await
                .is_err()
        );
        let id = raise(&mut tx, run, example(&STOPPED_UNIT)).await?.unwrap();
        tx.commit().await?;
        let first = list(&db, "tester").await?.remove(0);
        assert!(list(&db, "other").await?.is_empty());
        for change in [
            "what=' '",
            "why=E'\\t'",
            "meanwhile=''",
            "go_label='',skip_label=NULL",
            "go_label=NULL,skip_label=NULL,stop_label=NULL",
        ] {
            let error = sqlx::query(&format!("UPDATE standstills SET {change}"))
                .execute(&db)
                .await
                .unwrap_err();
            assert!(error.as_database_error().unwrap().is_check_violation());
        }

        let mut tx = db.begin().await?;
        assert!(open(&mut tx, run, &STOPPED_UNIT).await?);
        let changed = STOPPED_UNIT
            .card("Unit 2 stopped", "No space.", "Unit 3 waits.")
            .unit(2, false, Some(0));
        assert_eq!(raise(&mut tx, run, changed).await?, Some(id));
        tx.commit().await?;
        let cards = list(&db, "tester").await?;
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0]["since"], first["since"]);
        assert_eq!(cards[0]["why"], "No space.");
        assert_eq!(
            cards[0]["buttons"],
            json!({"go":"Go on with unit 2","stop":"Stop the sprint"})
        );
        let line = || sqlx::query_scalar::<_, String>("SELECT progress FROM runs").fetch_one(&db);
        assert_eq!(cards[0]["what"], line().await?);
        assert!(settle(&db, id, "tester", "skip").await.is_err());
        let mut tx = db.begin().await?;
        close(&mut tx, run, &STOPPED_UNIT).await?;
        tx.commit().await?;
        assert_eq!(line().await?, "Queued");
        assert!(list(&db, "tester").await?.is_empty());
        assert!(
            sqlx::query_scalar::<_, bool>(
                "SELECT state='closed' AND answer IS NULL FROM standstills"
            )
            .fetch_one(&db)
            .await?
        );

        let mut tx = db.begin().await?;
        let id = raise(&mut tx, run, example(&HOST_FAILURE)).await?.unwrap();
        tx.commit().await?;
        sqlx::query("UPDATE standstills SET audience='admins' WHERE id=$1")
            .bind(id)
            .execute(&db)
            .await?;
        assert_eq!(list(&db, "other").await?.len(), 1);
        let (a, b) = tokio::join!(
            settle(&db, id, "tester", "go"),
            settle(&db, id, "other", "stop")
        );
        assert_ne!(a.is_ok(), b.is_ok());
        let choice = if a.is_ok() { "go" } else { "stop" };
        let mut tx = db.begin().await?;
        assert_eq!(raise(&mut tx, run, example(&HOST_FAILURE)).await?, None);
        assert_eq!(
            take(&mut tx, run, &HOST_FAILURE).await?.as_deref(),
            Some(choice)
        );
        tx.rollback().await?;
        let mut tx = db.begin().await?;
        assert_eq!(
            take(&mut tx, run, &HOST_FAILURE).await?.as_deref(),
            Some(choice)
        );
        tx.commit().await?;
        let mut tx = db.begin().await?;
        assert!(take(&mut tx, run, &HOST_FAILURE).await?.is_none());
        let short = Kind {
            buttons: [Some("Keep waiting"), None, Some("Stop")],
            wait: Some(10.),
            ..CHAT
        };
        let id = raise(&mut tx, run, example(&short)).await?.unwrap();
        tx.commit().await?;
        settle(&db, id, "tester", "go").await.unwrap();
        let mut tx = db.begin().await?;
        assert!(raise(&mut tx, run, example(&short)).await?.is_none());
        // Advance the stored clock rather than sleeping.
        sqlx::query("UPDATE standstills SET answered_at=now()-(wait_seconds+1)*interval '1 second' WHERE id=$1")
            .bind(id).execute(&mut *tx).await?;
        let next = raise(&mut tx, run, example(&short)).await?.unwrap();
        assert_ne!(next, id);
        close(&mut tx, run, &CHAT).await?;
        raise(&mut tx, run, example(&HOST_FAILURE).passes_after(30.))
            .await?
            .unwrap();
        tx.commit().await?;
        assert!(list(&db, "tester").await?[0]["passes_at"].is_string());

        let server: Uuid = sqlx::query_scalar("INSERT INTO standstills(subject,kind,owner_login,audience,
            what,why,meanwhile,href,stop_label) VALUES(gen_random_uuid(),'update','local','server',
            'Update paused','Busy','Work continues','?tab=settings','Cancel the update') RETURNING id")
            .fetch_one(&db).await?;
        assert!(list(&db, "other").await?.is_empty());
        assert!(settle(&db, server, "other", "stop").await.is_err());
        assert_eq!(list(&db, "local").await?.len(), 1);
        settle(&db, server, "local", "stop").await.unwrap();
        Ok(())
    }
}
