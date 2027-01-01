//! Marks against a real database: who can mark, when, and what counts.
use super::*;
use crate::test_db::{Cluster, app};
use serde::Deserialize;

#[derive(Serialize, Deserialize, Default)]
struct Verdict {
    said: Option<String>,
}

impl Mark for Verdict {
    const WORD: &'static str = "review";
    const HELP: &'static str = "sc review approve | changes";

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        let word = args.text("what to mark")?;
        if !["approve", "changes"].contains(&word.as_str()) {
            return Err(format!("sc review has no “{word}”."));
        }
        self.said = Some(word.clone());
        Ok(format!("Marked: {word}."))
    }

    fn missing(&self) -> Option<String> {
        self.said
            .is_none()
            .then(|| "You have not marked the review.".into())
    }
}

struct Advice;

impl Follow for Advice {
    fn follow<'a>(&'a self, _: &'a Grant, said: &'a str) -> Following<'a> {
        Box::pin(async move { Some(format!("Advice on: {said}")) })
    }
}

async fn mark(grant: &Grant, words: &[&str]) -> Result<String, String> {
    grant
        .run(words.iter().map(|w| w.to_string()).collect())
        .await
}

#[test]
fn only_the_command_of_the_running_turn_marks() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("marks database tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let db = cluster.pool("postgres").await;
        // Only what a mark reads. The migration itself is part of it.
        sqlx::raw_sql(
            "CREATE TABLE runs(id uuid PRIMARY KEY,parent_run uuid,status text NOT NULL DEFAULT 'running',
                cancel_requested boolean NOT NULL DEFAULT false,delivery jsonb,review_fingerprint bytea,
                step text,step_round integer,item_id bigint,created_at timestamptz NOT NULL DEFAULT clock_timestamp());
             CREATE TABLE github_receipts(run_id uuid,fingerprint bytea);
             CREATE FUNCTION reviewed_version(r runs) RETURNS bytea LANGUAGE sql AS
                 $$ SELECT sha256(convert_to(r.delivery::text,'UTF8')) $$;
             INSERT INTO runs(id,delivery) SELECT gen_random_uuid(),jsonb_build_object('rounds',
                 jsonb_build_array(jsonb_build_object('left',word))) FROM unnest(ARRAY['None.','The export']) word;
             UPDATE runs r SET review_fingerprint=reviewed_version(r);
             INSERT INTO github_receipts SELECT id,review_fingerprint FROM runs",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!("../../migrations/0185_agent_marks.sql"))
            .execute(&db)
            .await
            .unwrap();
        // An approval from before keeps its seal, and "None" left nothing.
        let old: Vec<(String, bool)> = sqlx::query_as(
            "SELECT r.delivery#>>'{rounds,0,left}',g.fingerprint=reviewed_version(r)
                AND r.review_fingerprint=g.fingerprint
             FROM runs r JOIN github_receipts g ON g.run_id=r.id ORDER BY 1",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(old, [(String::new(), true), ("The export".into(), true)]);
        let app = app(db.clone());
        let (work, step) = (Uuid::new_v4(), Uuid::new_v4());
        sqlx::query("INSERT INTO runs(id,parent_run) VALUES($1,NULL),($2,$1)")
            .bind(work)
            .bind(step)
            .execute(&db)
            .await
            .unwrap();
        let grant = Grant::new(&app, step)
            .may(Verdict::default(), "tree-1")
            .await
            .unwrap();
        assert!(grant.missing().await.unwrap().is_some());

        // A wrong word is told at once and marks nothing.
        assert!(mark(&grant, &["review", "fine"]).await.is_err());
        assert!(mark(&grant, &["review", "approve", "extra"]).await.is_err());
        assert!(mark(&grant, &["review", "help"]).await.unwrap().contains("Nothing is marked yet"));
        assert!(grant.read::<Verdict>().await.unwrap().said.is_none());

        // The later mark replaces the earlier one.
        mark(&grant, &["review", "approve"]).await.unwrap();
        mark(&grant, &["review", "changes"]).await.unwrap();
        assert_eq!(grant.read::<Verdict>().await.unwrap().said.as_deref(), Some("changes"));
        assert!(grant.missing().await.unwrap().is_none());

        // A role that was not given the word cannot use it.
        let other = Grant::new(&app, step);
        assert!(mark(&other, &["review", "approve"]).await.is_err());

        // A whole mark from before something belonged beside it is made anew.
        grant.renew::<Verdict>(&[]).await.unwrap();
        assert!(grant.read::<Verdict>().await.is_ok());
        let kept = sqlx::query_scalar::<_, Value>("SELECT marks FROM runs WHERE id=$1")
            .bind(step).fetch_one(&db).await.unwrap();
        grant.renew::<Verdict>(&["check"]).await.unwrap();
        assert!(grant.read::<Verdict>().await.is_err());
        sqlx::query("UPDATE runs SET marks=$2 WHERE id=$1").bind(step).bind(kept)
            .execute(&db).await.unwrap();

        // What was given about the same thing stays, and about another goes.
        let same = Grant::new(&app, step).may(Verdict::default(), "tree-1").await.unwrap();
        assert!(same.read::<Verdict>().await.unwrap().said.is_some());
        let new = Grant::new(&app, step).may(Verdict::default(), "tree-2").await.unwrap();
        assert!(new.read::<Verdict>().await.unwrap().said.is_none());

        // Stopped work and an ended turn take no mark.
        for (row, column) in [(work, "cancel_requested=true"), (step, "status='complete'")] {
            sqlx::raw_sql(&format!("UPDATE runs SET {column} WHERE id='{row}'"))
                .execute(&db)
                .await
                .unwrap();
            assert_eq!(mark(&new, &["review", "approve"]).await.unwrap_err(), ENDED);
            sqlx::raw_sql("UPDATE runs SET status='running',cancel_requested=false")
                .execute(&db)
                .await
                .unwrap();
        }

        // Words that sound like approval mark nothing: the turn is asked,
        // once, and what it said is kept for people.
        let said = r#"{"verdict":"approved"} I approve this."#;
        let asked = question(&new, said).await.unwrap().unwrap();
        assert!(asked.starts_with("You have not marked the review."));
        assert!(question(&new, "Approved!").await.unwrap().is_none());
        assert!(new.read::<Verdict>().await.unwrap().said.is_none());
        assert_eq!(new.words("Approved!".into()), format!("{said}\n\nApproved!"));
        // The next model is asked anew.
        assert!(question(&new.fresh(), "").await.unwrap().is_some());
        // Once all is marked, the host adds what it has to say, once.
        let on = new.fresh().then(Arc::new(Advice));
        mark(&on, &["review", "approve"]).await.unwrap();
        assert_eq!(question(&on, "Done.").await.unwrap().unwrap(), "Advice on: Done.");
        assert_eq!(on.followed().unwrap(), "Done.");
        assert!(question(&on, "Kept.").await.unwrap().is_none());
        assert_eq!(on.words("Kept.".into()), "Done.\n\nKept.");

        // A turn that was cut off hands its marks to the same step of the
        // same unit. One that ended keeps them.
        let lead = Lead { provider: "codex".into(), model: None, effort: None };
        for (unit, ended, taken) in [(1, false, true), (2, false, false), (1, true, false)] {
            let (old, next) = (Uuid::new_v4(), Uuid::new_v4());
            sqlx::query("DELETE FROM runs WHERE step='review'").execute(&db).await.unwrap();
            sqlx::query("INSERT INTO runs(id,parent_run,step,item_id) VALUES($1,$3,'review',1),($2,$3,'review',$4)")
                .bind(old)
                .bind(next)
                .bind(work)
                .bind(unit)
                .execute(&db)
                .await
                .unwrap();
            let cut = Grant::new(&app, old).may(Verdict::default(), "tree-1").await.unwrap();
            cut.open(&lead).await.unwrap();
            mark(&cut, &["review", "approve"]).await.unwrap();
            if ended {
                cut.end("Approved.").await.unwrap();
            }
            sqlx::query("UPDATE runs SET status='complete' WHERE id=$1").bind(old).execute(&db).await.unwrap();
            let on = Grant::new(&app, next);
            on.take_over::<Verdict>("tree-1").await.unwrap();
            let on = on.may(Verdict::default(), "tree-1").await.unwrap();
            assert_eq!(on.read::<Verdict>().await.unwrap().whole(), taken);
            assert_eq!(on.before().await.unwrap().map(|(by, ..)| by), taken.then(|| lead.clone()));
        }
    });
}

/// Counts what it does, and fails on the word `fail`.
struct Sender(Arc<Mutex<Vec<String>>>);

impl Act for Sender {
    fn word(&self) -> &'static str {
        "message"
    }
    fn help(&self) -> String {
        "sc message send".into()
    }
    fn reads(&self, words: &[String]) -> bool {
        words.first().is_some_and(|w| w == "list")
    }
    fn act(&self, mut args: Args) -> Acting<'_> {
        Box::pin(async move {
            let text = args.text("the text")?;
            // Long enough for the next command to come in meanwhile.
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            self.0.lock().unwrap().push(text.clone());
            match text.as_str() {
                "fail" => Err("It did not go.".into()),
                _ => Ok(format!("Sent {text}.")),
            }
        })
    }
}

#[test]
fn an_act_runs_once_in_order_and_only_in_its_turn() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("act tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let db = cluster.pool("postgres").await;
        sqlx::raw_sql(
            "CREATE TABLE runs(id uuid PRIMARY KEY,marks jsonb,status text NOT NULL DEFAULT 'running',
                cancel_requested boolean NOT NULL DEFAULT false)",
        )
        .execute(&db)
        .await
        .unwrap();
        let run = Uuid::new_v4();
        sqlx::query("INSERT INTO runs(id) VALUES($1)")
            .bind(run)
            .execute(&db)
            .await
            .unwrap();
        let sent = Arc::new(Mutex::new(Vec::new()));
        let count = || sent.lock().unwrap().len();
        let app = app(db.clone());
        let grant = Grant::new(&app, run).can(Sender(sent.clone()));

        // Two at once run one after the other.
        let (a, b) = tokio::join!(mark(&grant, &["message", "one"]), mark(&grant, &["message", "two"]));
        assert_eq!((a.unwrap(), b.unwrap()), ("Sent one.".into(), "Sent two.".into()));
        assert_eq!(*sent.lock().unwrap(), ["one", "two"]);

        // The answer was lost: the same words bring it back and do nothing,
        // also when the turn goes on in another process.
        let resumed = Grant::new(&app, run).can(Sender(sent.clone()));
        for grant in [&grant, &resumed] {
            let again = mark(grant, &["message", "one"]).await.unwrap();
            assert!(again.starts_with(DONE_BEFORE) && again.ends_with("Sent one."));
        }
        assert_eq!(count(), 2);
        mark(&grant, &["message", "one", "--again"]).await.unwrap();
        assert_eq!(count(), 3);
        assert_eq!(resumed.did(true).await.unwrap(), ["Sent two.", "Sent one."]);

        // What did not happen can be tried again, and reading always can.
        for _ in 0..2 {
            assert_eq!(mark(&grant, &["message", "fail"]).await.unwrap_err(), "It did not go.");
            mark(&grant, &["message", "list"]).await.unwrap();
        }
        assert_eq!(count(), 7);

        // Cut off before it answered: nobody knows, so it does not run again.
        sqlx::query("UPDATE runs SET marks=jsonb_set(marks,'{done,0,said}','null')")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(mark(&grant, &["message", "two"]).await.unwrap_err(), CUT_OFF);

        // A turn that stops waiting does not stop a command under way.
        let dropped = mark(&grant, &["message", "late"]);
        let waited = tokio::time::timeout(std::time::Duration::from_millis(5), dropped);
        assert!(waited.await.is_err());
        grant.settled().await;
        assert_eq!(sent.lock().unwrap().last().unwrap(), "late");

        // Another role has no such word, a word alone explains itself, and an
        // ended or stopped turn does nothing more.
        let other = Grant::new(&app, run);
        assert!(mark(&other, &["message", "x"]).await.unwrap_err().starts_with("This turn has no sc message."));
        assert!(mark(&grant, &["message"]).await.unwrap().starts_with("sc message send"));
        for column in ["cancel_requested=true", "status='complete'"] {
            sqlx::raw_sql(&format!("UPDATE runs SET cancel_requested=false,status='running'; UPDATE runs SET {column}"))
                .execute(&db)
                .await
                .unwrap();
            assert_eq!(mark(&grant, &["message", "x"]).await.unwrap_err(), ENDED);
        }
        assert_eq!(count(), 8);
    });
}
