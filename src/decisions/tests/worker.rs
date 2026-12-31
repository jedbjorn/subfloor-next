//! The worker against a real database, without Jev and without a model: the
//! wait from stored times and turn records, the queues, what a job does with
//! Jev off, making room, the log, and what is found after an interruption.
//! What Jev's answers lead to is in the suite `decision-review`.
use super::*;
use crate::decisions::{packets, worker};

async fn start() -> Option<(Cluster, Case)> {
    let Some(cluster) = Cluster::start() else {
        eprintln!("worker tests skipped: PostgreSQL server tools are not installed");
        return None;
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    let c = Case {
        app: app(db),
        turns: Default::default(),
    };
    c.exec(&format!(
        "ALTER TABLE projects DROP CONSTRAINT active_assignment;
         INSERT INTO operators(login) VALUES('{OWNER}'),('{MEMBER}');
         INSERT INTO projects(id,path,name,mode,dev,verify) VALUES('{P}','/nowhere/p','p','small','true','true'),
            ('{Q}','/nowhere/q','q','small','true','true');
         INSERT INTO members(project_id,login,role) VALUES('{P}','{OWNER}','admin'),('{P}','{MEMBER}','user'),('{Q}','{OWNER}','admin');
         INSERT INTO streams(id,project_id,name,purpose) VALUES('{S1}','{P}','Own','What is ours'),('{S2}','{P}','Other','The rest'),
            ('{SQ}','{Q}','Far','');
         INSERT INTO features(id,project_id,title,status,stream_id) VALUES('{F1}','{P}','Home','next','{S1}'),
            ('{F2}','{P}','Other','next','{S2}'),('{F3}','{P}','Loose','next',NULL)"
    ))
    .await;
    Some((cluster, c))
}

impl Case {
    /// A turn the person started in a chat of theirs, `ago` seconds ago. It
    /// finished a second later, or is still running.
    async fn said(&self, chat: u128, ago: i64, running: bool, said: &str) -> Uuid {
        let n = self.turns.get() + 1;
        self.turns.set(n);
        let (run, chat) = (
            Uuid::from_u128(0xa000 + n as u128),
            Uuid::from_u128(0xc0de_0000 + chat),
        );
        let (status, finished) = match running {
            true => ("running", "NULL".to_owned()),
            false => (
                "complete",
                format!("clock_timestamp()-make_interval(secs=>{})", ago - 1),
            ),
        };
        self.exec(&format!(
            "INSERT INTO conversations(id,project_id,owner_login,role,title) VALUES('{chat}','{P}','{OWNER}','DEV','chat')
                ON CONFLICT DO NOTHING;
             INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,feature_id,status,answer,created_at,finished_at)
                VALUES('{run}','{chat}','ask','{said}','true','true','{F1}','{status}','Reply to: {said}',
                    clock_timestamp()-make_interval(secs=>{ago}),{finished});
             INSERT INTO run_requests(project_id,login,request_id,payload_hash,run_id) VALUES('{P}','{OWNER}','{run}','','{run}')"
        ))
        .await;
        run
    }

    async fn filed_in(&self, run: Uuid, body: &str) -> store::Entry {
        self.file_in(OWNER, run, body, false, false).await.unwrap();
        let found: Uuid = sqlx::query_scalar(
            "SELECT e.id FROM entries e JOIN run_record_writes w ON w.item_id=e.id WHERE w.run_id=$1 AND e.body=$2",
        )
        .bind(run)
        .bind(body)
        .fetch_one(&self.app.db)
        .await
        .unwrap();
        self.entry(found).await
    }

    /// The jobs whose wait is over, in the order they are taken, with held.
    async fn ready(&self) -> String {
        self.text(
            "SELECT coalesce(string_agg(d.body||CASE WHEN j.held THEN ' held' ELSE '' END,', ' ORDER BY j.queued_at,j.id),'')
             FROM entry_jobs j JOIN entries d ON d.id=j.entry_id
             WHERE j.finished_at IS NULL AND j.ready_at IS NOT NULL",
        )
        .await
    }

    /// The decisions of the owner in force in one stream, or with none in the whole project.
    async fn in_force(&self, stream: Option<&str>) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT body FROM entries WHERE kind='decision' AND owner=$1 AND current AND project_id=$2
                AND stream_id IS NOT DISTINCT FROM $3 ORDER BY created_at,body",
        )
        .bind(OWNER)
        .bind(id(P))
        .bind(stream.map(id))
        .fetch_all(&self.app.db)
        .await
        .unwrap()
    }

    /// Decisions as lines in force in a stream of the owner, each with a score.
    async fn seed(&self, stream: &str, lines: &[(&str, Option<f64>)]) {
        for (n, (body, impact)) in lines.iter().enumerate() {
            sqlx::query(
                "INSERT INTO decisions(project_id,author,body,status,memory,stream_id,impact,created_at)
                 VALUES($1,$2,$3,'active',true,$4,$5,now()-make_interval(days=>30,secs=>-$6))",
            )
            .bind(id(P))
            .bind(OWNER)
            .bind(body)
            .bind(id(stream))
            .bind(impact)
            .bind(n as f64)
            .execute(&self.app.db)
            .await
            .unwrap();
        }
    }

    async fn release(&self) -> String {
        worker::release(&self.app.db).await.unwrap();
        self.ready().await
    }
}

/// Criterion 5: no job is ready before the third later turn has finished,
/// and with no further turn none before five minutes. Entries filed in that
/// window in one chat go together, in order.
#[tokio::test]
async fn the_wait_is_worked_out_from_stored_times_and_turns() {
    let Some((_cluster, c)) = start().await else {
        return;
    };
    // Filed in a turn that just finished. Two later turns have finished and
    // a third is running: nothing is ready.
    let first = c.said(1, 100, false, "Prices in euros").await;
    c.filed_in(first, "Prices are in euros.").await;
    assert_eq!(c.release().await, "");
    let second = c.said(1, 80, false, "And no decimals").await;
    c.filed_in(second, "Prices have no decimals.").await;
    c.said(1, 60, false, "Go on").await;
    assert_eq!(c.release().await, "");
    let running = c.said(1, 40, true, "One more").await;
    assert_eq!(c.release().await, "");
    // The third later turn finishes: the first entry's wait is over, and the
    // one filed while it waited goes with it. The chat is live: not held.
    c.exec(&format!(
        "UPDATE runs SET status='complete',finished_at=clock_timestamp() WHERE id='{running}'"
    ))
    .await;
    assert_eq!(
        c.release().await,
        "Prices are in euros., Prices have no decimals."
    );
    // What followed is in `after`, for each from its own turn on, with the
    // turns before it, and becomes its evidence.
    let job = |entry: Uuid| {
        let db = c.app.db.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>("SELECT run_id FROM entry_jobs WHERE entry_id=$1")
                .bind(entry)
                .fetch_one(&db)
                .await
                .unwrap()
        }
    };
    let (e1, e2) = (
        c.filed_in_again(first).await,
        c.filed_in_again(second).await,
    );
    let (around, later) = worker::around(&c.app.db, &e1, Some(job(e1.id).await))
        .await
        .unwrap();
    let block = packets::context(&around).block;
    assert_eq!(block["said"], serde_json::json!(["Prices in euros"]));
    assert_eq!(block["reply"], "Reply to: Prices in euros");
    assert_eq!(block["before"], serde_json::json!([]));
    assert_eq!(
        block["after"],
        serde_json::json!([{"person": "And no decimals", "assistant": "Reply to: And no decimals"},
            {"person": "Go on", "assistant": "Reply to: Go on"}, {"person": "One more", "assistant": "Reply to: One more"}])
    );
    assert_eq!((block["after_turns"].as_i64(), later.len()), (Some(3), 3));
    let (around, later) = worker::around(&c.app.db, &e2, Some(job(e2.id).await))
        .await
        .unwrap();
    let block = packets::context(&around).block;
    assert_eq!(
        block["before"],
        serde_json::json!([{"person": "Prices in euros", "assistant": "Reply to: Prices in euros"}])
    );
    assert_eq!((block["after_turns"].as_i64(), later.len()), (Some(2), 2));

    // With no further turn: not before five minutes after the turn finished,
    // and then held, for the person's next turn.
    let alone = c.said(2, 280, false, "Reports as PDF").await;
    c.filed_in(alone, "Reports are PDF.").await;
    assert!(!c.release().await.contains("Reports"));
    c.exec(&format!(
        "UPDATE runs SET finished_at=clock_timestamp()-interval '301 seconds' WHERE id='{alone}'"
    ))
    .await;
    assert!(c.release().await.ends_with("Reports are PDF. held"));
    // While a turn of that chat is running nothing is ready, however long ago.
    let busy = c.said(3, 900, false, "Dates in ISO").await;
    c.filed_in(busy, "Dates are ISO.").await;
    let still = c.said(3, 800, true, "Thinking").await;
    assert!(!c.release().await.contains("Dates"));
    // A turn that failed or was stopped has finished.
    c.exec(&format!("UPDATE runs SET status='cancelled',finished_at=clock_timestamp()-interval '400 seconds' WHERE id='{still}'")).await;
    assert!(c.release().await.contains("Dates are ISO. held"));
    // Only turns the person started count toward the three: one the host
    // started in that chat, which no request of the person stands behind,
    // does not.
    let own = c.said(4, 100, false, "Names in lower case").await;
    c.filed_in(own, "Names are lower case.").await;
    for ago in [90, 80, 70] {
        let launched = c.said(4, ago, false, "A turn the host started").await;
        c.exec(&format!(
            "DELETE FROM run_requests WHERE run_id='{launched}'"
        ))
        .await;
    }
    assert!(!c.release().await.contains("Names"));

    // An edit waits five minutes from its last change.
    let edited = store::edit(
        &c.app,
        OWNER,
        e2.id,
        store::Edit {
            revision: e2.revision,
            body: Some("Prices carry no decimals.".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(!c.release().await.contains("carry"));
    c.exec(&format!("UPDATE entry_jobs SET queued_at=clock_timestamp()-interval '299 seconds' WHERE entry_id='{edited}'")).await;
    assert!(!c.release().await.contains("carry"));
    c.exec(&format!("UPDATE entry_jobs SET queued_at=clock_timestamp()-interval '301 seconds' WHERE entry_id='{edited}'")).await;
    assert!(c.release().await.contains("Prices carry no decimals. held"));

    // In reviewed work the person's live updates and answers are the turns:
    // three more of them, or five minutes after the last.
    let work = c.said(5, 500, true, "A launch request").await;
    c.exec(&format!(
        "UPDATE runs SET kind='build',delivery='{{}}' WHERE id='{work}'"
    ))
    .await;
    let update = |n: u128, ago: i64| {
        format!(
            "INSERT INTO run_inputs(id,run_id,body,created_at) VALUES('{}','{work}','Update {n}',clock_timestamp()-make_interval(secs=>{ago}))",
            Uuid::from_u128(0xbeef00 + n)
        )
    };
    c.exec(&update(0, 400)).await;
    let steered = c.filed_in(work, "The old export stays.").await;
    c.exec(&format!("UPDATE entry_jobs SET queued_at=clock_timestamp()-interval '390 seconds' WHERE entry_id='{}'", steered.id)).await;
    c.exec(&update(1, 200)).await;
    c.exec(&update(2, 100)).await;
    assert!(!c.release().await.contains("old export"));
    let (around, later) = worker::around(&c.app.db, &steered, Some(work))
        .await
        .unwrap();
    assert_eq!(
        (around.said.as_slice(), around.before.len(), later.len()),
        (["Update 0".to_owned()].as_slice(), 0, 2)
    );
    assert_eq!(
        around
            .after
            .iter()
            .map(|t| t.person.as_str())
            .collect::<Vec<_>>(),
        ["Update 1", "Update 2"]
    );
    c.exec(&update(3, 50)).await;
    let ready = c.release().await;
    assert!(
        ready.contains("The old export stays.") && !ready.contains("The old export stays. held"),
        "{ready}"
    );
    let other = c.said(6, 500, true, "Another launch").await;
    c.exec(&format!(
        "UPDATE runs SET kind='build',delivery='{{}}' WHERE id='{other}'"
    ))
    .await;
    c.exec(&format!("INSERT INTO run_inputs(id,run_id,body,created_at) VALUES('{}','{other}','Keep the logs',clock_timestamp()-interval '450 seconds')", Uuid::from_u128(0xfeed))).await;
    let quiet = c.filed_in(other, "Logs are kept.").await;
    c.exec(&format!("UPDATE entry_jobs SET queued_at=clock_timestamp()-interval '299 seconds' WHERE entry_id='{}'", quiet.id)).await;
    assert!(!c.release().await.contains("Logs"));
    c.exec(&format!("UPDATE entry_jobs SET queued_at=clock_timestamp()-interval '301 seconds' WHERE entry_id='{}'", quiet.id)).await;
    assert!(c.release().await.contains("Logs are kept. held"));
}

impl Case {
    async fn filed_in_again(&self, run: Uuid) -> store::Entry {
        self.filed(run).await
    }
}

/// Criterion 17 and D12: the limit is one number and holds without Jev. The
/// log names why the pass went no further and holds no text.
#[tokio::test]
async fn with_jev_off_a_job_adds_the_later_evidence_and_makes_room() {
    let Some((_cluster, c)) = start().await else {
        return;
    };
    let db = &c.app.db;
    // Twenty lines in one stream: one marked, one without a score, the rest
    // scored. Another stream and the whole project hold lines of their own.
    let mut lines: Vec<(String, Option<f64>)> = (1..=18)
        .map(|n| (format!("Line {n:02}"), Some(0.40 + n as f64 / 100.0)))
        .collect();
    lines.push(("Put off".into(), Some(0.99)));
    lines.push(("No score".into(), None));
    let seeded: Vec<(&str, Option<f64>)> = lines
        .iter()
        .map(|(body, impact)| (body.as_str(), *impact))
        .collect();
    c.seed(S1, &seeded).await;
    c.exec("UPDATE decisions SET later=true WHERE body='Put off'")
        .await;
    c.seed(S2, &[("Elsewhere", Some(0.01))]).await;
    // A long record that has not had its pass takes no place and does not leave.
    c.exec(&format!(
        "INSERT INTO decisions(project_id,author,body,status,stream_id,distil,distil_from)
         VALUES('{P}','{OWNER}',E'A long record\nof two lines','active','{S1}','waits',now()+interval '1 hour')"
    ))
    .await;

    // The 21st entry, with a turn after it. Its wait ends on the five minutes.
    let turn = c.said(1, 400, false, "Totals in euros").await;
    let new = c.filed_in(turn, "Totals are in euros.").await;
    let after = c.said(1, 350, false, "With the symbol in front").await;
    worker::round(&c.app).await.unwrap();
    let now = c.in_force(Some(S1)).await;
    // It stays, and the weakest other one left: the marked one first.
    assert_eq!(now.len(), 21, "{now:?}");
    assert!(
        now.contains(&"Totals are in euros.".to_owned()) && !now.contains(&"Put off".to_owned())
    );
    assert!(now.contains(&"A long record\nof two lines".to_owned()));
    assert_eq!(c.in_force(Some(S2)).await, ["Elsewhere"]);
    // On a receipt, held for the person's next turn, with Undo.
    let shown = store::receipts(db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (
            &shown[0]["action"],
            &shown[0]["entry"]["body"],
            &shown[0]["limit"],
            &shown[0]["held"]
        ),
        (
            &serde_json::json!("left"),
            &serde_json::json!("Put off"),
            &serde_json::json!(20),
            &serde_json::json!(true)
        )
    );
    // The evidence now holds what the person said in the turn that followed.
    let e = c.entry(new.id).await;
    assert_eq!(
        e.sources.iter().map(|s| s.run).collect::<Vec<_>>(),
        [turn, after]
    );
    // The log: one row for the job with the reason and how many turns
    // followed, one for the action. No request was made.
    assert_eq!(
        c.text(&format!(
            "SELECT string_agg(concat_ws(':',l.event,l.action,l.reason,l.after_turns,l.requests,l.writer_calls,l.cut),',' ORDER BY l.id)
             FROM entry_log l WHERE l.job_id=(SELECT id FROM entry_jobs WHERE entry_id='{}')",
            new.id
        ))
        .await,
        "action:left,judged:off:1:0:0:f"
    );
    assert_eq!(
        c.text(&format!(
            "SELECT ended FROM entry_jobs WHERE entry_id='{}'",
            new.id
        ))
        .await,
        "off"
    );

    // Lowered to 10: nothing leaves at saving. The next job in the list
    // brings it to 10: the lowest scores, the entry just recorded never, one
    // without a score counting as 0.5.
    c.exec("UPDATE decision_settings SET entry_limit=10").await;
    assert_eq!(c.in_force(Some(S1)).await.len(), 21);
    let turn = c.said(2, 400, false, "Tax is shown").await;
    c.filed_in(turn, "Tax is shown on every total.").await;
    worker::round(&c.app).await.unwrap();
    let now = c.in_force(Some(S1)).await;
    assert_eq!(
        now,
        [
            "Line 11",
            "Line 12",
            "Line 13",
            "Line 14",
            "Line 15",
            "Line 16",
            "Line 17",
            "Line 18",
            "A long record\nof two lines",
            "Totals are in euros.",
            "Tax is shown on every total."
        ]
        .map(String::from)
    );
    // "No score" (0.5) left before "Line 11" (0.51); "Totals", unscored and
    // newer, stays over "Line 10" (0.50), the older of the two at 0.5.
    assert_eq!(
        c.text("SELECT count(*)::text FROM entry_receipts WHERE action='left'")
            .await,
        "12"
    );
    // Undo brings one back, and it is not the next to leave.
    let receipt: Uuid = sqlx::query_scalar(
        "SELECT r.id FROM entry_receipts r JOIN entries e ON e.id=r.entry_id WHERE e.body='Line 01'",
    )
    .fetch_one(db)
    .await
    .unwrap();
    store::undo(&c.app, OWNER, receipt).await.unwrap();
    let turn = c.said(3, 400, false, "Totals are bold").await;
    c.filed_in(turn, "Totals are bold.").await;
    worker::round(&c.app).await.unwrap();
    let now = c.in_force(Some(S1)).await;
    assert!(
        now.contains(&"Line 01".to_owned()) && now.contains(&"Totals are bold.".to_owned()),
        "{now:?}"
    );
    // The two without a score went, at 0.5, before "Line 11" at 0.51.
    assert!(
        !now.contains(&"Totals are in euros.".to_owned())
            && !now.contains(&"Tax is shown on every total.".to_owned()),
        "{now:?}"
    );
    assert_eq!(now.len(), 11);
    // Raised to 30: nothing comes back.
    c.exec("UPDATE decision_settings SET entry_limit=30").await;
    let turn = c.said(4, 400, false, "Totals are right-aligned").await;
    c.filed_in(turn, "Totals are right-aligned.").await;
    worker::round(&c.app).await.unwrap();
    assert_eq!(c.in_force(Some(S1)).await.len(), 12);

    // The same number holds for the other lists: a person's preferences of
    // one project, and the decisions related to one stream, where what goes
    // is the mark and a mark the person set is the last to go.
    c.exec("UPDATE decision_settings SET entry_limit=5").await;
    c.exec(&format!(
        "INSERT INTO preferences(login,project_id,body,impact) SELECT '{OWNER}','{P}','Habit '||n,n/10.0 FROM generate_series(1,5) n"
    ))
    .await;
    let turn = c.said(5, 400, false, "Short answers").await;
    c.file_in(OWNER, turn, "Answer briefly.", true, false)
        .await
        .unwrap();
    c.exec(&format!(
        "INSERT INTO decision_related(decision_id,stream_id,score,set_by)
         SELECT d.id,'{S2}',CASE WHEN d.body='Line 13' THEN 0.61 ELSE 0.9 END,CASE WHEN d.body='Line 14' THEN 'person' ELSE 'engine' END
         FROM decisions d WHERE d.status='active' AND d.stream_id='{S1}' AND d.body BETWEEN 'Line 11' AND 'Line 16'"
    ))
    .await;
    worker::round(&c.app).await.unwrap();
    assert_eq!(
        c.text(&format!("SELECT string_agg(body,',' ORDER BY body) FROM preferences WHERE login='{OWNER}' AND active AND project_id='{P}'")).await,
        "Answer briefly.,Habit 2,Habit 3,Habit 4,Habit 5"
    );
    let related = || async {
        c.text(&format!(
            "SELECT string_agg(d.body,',' ORDER BY d.body) FROM decision_related r JOIN decisions d ON d.id=r.decision_id
             WHERE r.stream_id='{S2}' AND r.removed_by IS NULL AND d.status='active'"
        ))
        .await
    };
    let before = related().await;
    assert_eq!(before.split(',').count(), 6, "{before}");
    let pass = store::Pass::default();
    let list = worker::List::Related(OWNER.into(), id(P), id(S2));
    worker::make_room(&c.app, &pass, &[list], &[])
        .await
        .unwrap();
    let after = related().await;
    assert!(
        !after.contains("Line 13") && after.contains("Line 14") && after.split(',').count() == 5,
        "{after}"
    );
    // The decision itself stays in force in its own stream.
    assert_eq!(
        c.text("SELECT status FROM decisions WHERE body='Line 13'")
            .await,
        "active"
    );

    // No row of the log holds a word of a line or of a message: its columns
    // are numbers, codes and identifiers.
    assert_eq!(
        c.text("SELECT string_agg(column_name||' '||udt_name,',' ORDER BY ordinal_position) FROM information_schema.columns
                WHERE table_name IN ('entry_log','entry_log_scores') AND udt_name IN ('text','varchar','jsonb','json','bpchar')").await,
        "owner text"
    );
}

/// What stands between a job and the entries it meets, and what is found
/// after an interruption.
#[tokio::test]
async fn queues_neighbours_and_what_an_interruption_leaves() {
    let Some((_cluster, c)) = start().await else {
        return;
    };
    let db = &c.app.db;
    c.exec(&format!(
        "INSERT INTO streams(id,project_id,name,parent_id) VALUES('00000000-0000-0000-0000-000000000054','{P}','Child','{S1}')"
    ))
    .await;
    const CHILD: &str = "00000000-0000-0000-0000-000000000054";
    c.seed(S1, &[("In the stream it was split from", Some(0.5))])
        .await;
    c.seed(S2, &[("In another stream", Some(0.5))]).await;
    c.seed(
        CHILD,
        &[("In the same stream", Some(0.5)), ("Taken back", Some(0.5))],
    )
    .await;
    c.exec(&format!(
        "UPDATE decisions SET read_as='taken_back' WHERE body='Taken back';
         INSERT INTO decisions(project_id,author,body,status,memory,impact) VALUES('{P}','{OWNER}','For the whole project','active',true,0.5);
         INSERT INTO decisions(project_id,author,body,status,memory,stream_id) VALUES('{P}','{MEMBER}','A teammate''s','active',true,'{CHILD}')"
    ))
    .await;
    // An entry in the child stream meets its own stream's and those of the
    // stream it was split from: never another stream's, the whole project's
    // or another person's.
    let turn = c.said(1, 400, false, "Something new").await;
    let new = c.filed_in(turn, "A new line.").await;
    c.exec(&format!(
        "UPDATE decisions SET stream_id='{CHILD}' WHERE id='{}'",
        new.id
    ))
    .await;
    let new = c.entry(new.id).await;
    let met = |e: store::Entry| {
        let db = db.clone();
        async move {
            let found = worker::neighbours(&db, &e).await.unwrap();
            found
                .iter()
                .map(|n| format!("{}{}", n.e.body, if n.newer { " (newer)" } else { "" }))
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        met(new.clone()).await,
        [
            "In the stream it was split from",
            "In the same stream",
            "Taken back"
        ]
    );
    // One that still has a pass of its own to come is left to that pass.
    let turn = c.said(2, 400, false, "Something else").await;
    let waiting = c.filed_in(turn, "Still to be judged.").await;
    c.exec(&format!(
        "UPDATE decisions SET stream_id='{CHILD}' WHERE id='{}'",
        waiting.id
    ))
    .await;
    assert!(
        !met(new.clone())
            .await
            .contains(&"Still to be judged.".to_owned())
    );
    // A line of an older long record: what was said after the record is the
    // newer one of the pair. The other lines of its record are not met.
    c.exec(&format!(
        "INSERT INTO decisions(id,project_id,author,body,status,stream_id,created_at,retired_why)
            VALUES('00000000-0000-0000-0000-0000000000aa','{P}','{OWNER}',E'An old record\nof lines','obsolete','{CHILD}',now()-interval '90 days','distilled');
         INSERT INTO decisions(project_id,author,body,status,memory,stream_id,distilled_from)
            VALUES('{P}','{OWNER}','Line one of the old record','active',true,'{CHILD}','00000000-0000-0000-0000-0000000000aa'),
                  ('{P}','{OWNER}','Line two of the old record','active',true,'{CHILD}','00000000-0000-0000-0000-0000000000aa')"
    ))
    .await;
    let line: Uuid =
        sqlx::query_scalar("SELECT id FROM decisions WHERE body='Line one of the old record'")
            .fetch_one(db)
            .await
            .unwrap();
    assert_eq!(
        met(c.entry(line).await).await,
        [
            "In the stream it was split from (newer)",
            "In the same stream (newer)",
            "Taken back (newer)"
        ]
    );
    // And a line the engine combined from that line is as old as the record
    // was, however late it was written.
    let pass = store::Pass::default();
    let old = c.entry(line).await;
    let seeded: Uuid =
        sqlx::query_scalar("SELECT id FROM decisions WHERE body='In the same stream'")
            .fetch_one(db)
            .await
            .unwrap();
    assert_eq!(
        c.text(&format!(
            "SELECT (entry_said('{line}')<entry_said('{seeded}'))::text"
        ))
        .await,
        "true"
    );
    let record_date = c.text(&format!("SELECT entry_said('{line}')::text")).await;
    let other: Uuid =
        sqlx::query_scalar("SELECT id FROM decisions WHERE body='Line two of the old record'")
            .fetch_one(db)
            .await
            .unwrap();
    let done = store::combined(
        &c.app,
        &pass,
        old.seen(),
        &[c.entry(other).await.seen()],
        "Both lines of the old record",
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        c.text(&format!("SELECT entry_said('{}')::text", done.entry))
            .await,
        record_date
    );

    // Jev is asked only with the switch on and a key that was not refused.
    assert_eq!(worker::jev_off(db).await.unwrap(), Some("off"));
    c.exec("UPDATE decision_settings SET jev=true").await;
    assert_eq!(worker::jev_off(db).await.unwrap(), Some("no_key"));
    c.exec("INSERT INTO operators(login) VALUES('local');
            INSERT INTO vault_entries(kind,name,fingerprint,sealed) VALUES('typesafe','TypeSafe','f','\\x00')").await;
    assert_eq!(worker::jev_off(db).await.unwrap(), None);
    c.exec("UPDATE vault_entries SET check_status='rejected'")
        .await;
    assert_eq!(worker::jev_off(db).await.unwrap(), Some("rejected"));
    c.exec("UPDATE vault_entries SET check_status=NULL").await;

    // A long record of 16,001 bytes is not sent: it is left as it is with
    // the reason "too long" and rests. One that could not reach the writer
    // rests as well, and the next record of that queue is not started for a
    // while. What the person just said goes before any record.
    c.exec(&format!(
        "INSERT INTO decisions(project_id,author,body,status,distil,distil_from,created_at) VALUES
            ('{P}','{OWNER}',repeat('r',16001),'active','waits',now(),now()-interval '3 days'),
            ('{P}','{OWNER}',E'The second record\nwaits','active','waits',now(),now()-interval '2 days'),
            ('{P}','{OWNER}',E'The third record\nwaits','active','waits',now(),now()-interval '1 day')"
    ))
    .await;
    c.exec("UPDATE runs SET finished_at=clock_timestamp()-interval '400 seconds'")
        .await;
    worker::round(&c.app).await.unwrap();
    assert_eq!(
        c.text("SELECT string_agg(concat_ws(' ',left(body,10),distil,distil_why),',' ORDER BY created_at) FROM decisions
                WHERE distil IS NOT NULL AND status='active' AND body NOT LIKE 'A long%'").await,
        "rrrrrrrrrr rests too_long,The second rests unavailable,The third  waits"
    );
    assert_eq!(
        c.text("SELECT string_agg(concat_ws(' ',j.why,j.ended),',' ORDER BY j.started_at,j.id) FROM entry_jobs j WHERE j.started_at IS NOT NULL").await,
        "filed no_key,filed no_key,record too_long,record unavailable"
    );
    // A job in which Jev failed made no room and left every entry as it was.
    assert_eq!(
        c.text("SELECT count(*)::text FROM entry_receipts WHERE action<>'combined'")
            .await,
        "0"
    );
    assert_eq!(
        c.text("SELECT string_agg(DISTINCT concat_ws(':',event,action,reason),',' ORDER BY concat_ws(':',event,action,reason)) FROM entry_log
                WHERE event<>'action'").await,
        "judged:no_key,judged:too_long,judged:unavailable,refused:distilled:too_long,refused:distilled:unavailable"
    );
    // A research model that did not answer is a reason of its own, and the
    // queue rests after it the same way.
    c.exec("UPDATE entry_jobs SET ended='writer_unavailable' WHERE ended='unavailable'")
        .await;
    c.exec("UPDATE decisions SET distil_why='writer_unavailable' WHERE distil_why='unavailable'")
        .await;
    worker::round(&c.app).await.unwrap();
    assert_eq!(
        c.text("SELECT distil FROM decisions WHERE body LIKE 'The third%'")
            .await,
        "waits"
    );
    // Try again starts exactly one more pass.
    let rested: (Uuid, i32) =
        sqlx::query_as("SELECT id,revision FROM decisions WHERE distil_why='too_long'")
            .fetch_one(db)
            .await
            .unwrap();
    store::again(&c.app, OWNER, rested.0, rested.1)
        .await
        .unwrap();
    c.exec("UPDATE entry_jobs SET finished_at=finished_at-interval '1 hour' WHERE why='record'")
        .await;
    worker::round(&c.app).await.unwrap();
    assert_eq!(
        c.text("SELECT count(*)::text FROM entry_jobs WHERE why='record' AND ended='too_long'")
            .await,
        "2"
    );

    // A job that started and never ended was interrupted: it ends with that
    // reason, the record it was distilling rests, and nothing is asked again.
    let third: (Uuid, i32) =
        sqlx::query_as("SELECT id,revision FROM decisions WHERE body LIKE 'The third%'")
            .fetch_one(db)
            .await
            .unwrap();
    store::again(&c.app, OWNER, third.0, third.1).await.unwrap();
    let third = third.0;
    let before = c
        .text(&format!(
            "SELECT count(*)::text FROM entry_jobs WHERE entry_id='{third}'"
        ))
        .await;
    c.exec(&format!(
        "INSERT INTO entry_jobs(owner,kind,entry_id,project_id,why,ready_at,started_at)
         VALUES('{OWNER}','decision','{third}','{P}','record',now(),now())"
    ))
    .await;
    worker::interrupted(&c.app, false).await.unwrap();
    assert_eq!(
        c.text(&format!("SELECT distil FROM decisions WHERE id='{third}'"))
            .await,
        "waits"
    );
    worker::interrupted(&c.app, true).await.unwrap();
    assert_eq!(
        c.text(&format!("SELECT concat_ws(' ',d.distil,d.distil_why,j.ended) FROM decisions d JOIN entry_jobs j ON j.entry_id=d.id
            WHERE d.id='{third}' AND j.ended='interrupted'")).await,
        "rests interrupted interrupted"
    );
    worker::round(&c.app).await.unwrap();
    let jobs: i32 = before.parse::<i32>().unwrap() + 1;
    assert_eq!(
        c.text(&format!(
            "SELECT count(*)::text FROM entry_jobs WHERE entry_id='{third}'"
        ))
        .await,
        jobs.to_string()
    );

    // The receipts of a backlog show together, once no record waits there.
    let turn = c.said(9, 400, false, "A record of mine").await;
    let line = c.filed_in(turn, "A line that leaves.").await;
    c.exec("UPDATE entry_jobs SET finished_at=now(),ended='done' WHERE finished_at IS NULL")
        .await;
    let backlog = store::Pass {
        backlog: true,
        held: true,
        ..Default::default()
    };
    store::marked(&c.app, &backlog, line.seen(), "later")
        .await
        .unwrap()
        .unwrap();
    c.exec(&format!(
        "INSERT INTO decisions(project_id,author,body,status,distil,distil_from) VALUES('{P}','{OWNER}',E'One more\nrecord','active','waits',now()+interval '1 hour')"
    ))
    .await;
    worker::round(&c.app).await.unwrap();
    let marks = |shown: Vec<Value>| shown.iter().filter(|r| r["action"] == "mark").count();
    assert_eq!(
        marks(store::receipts(db, OWNER, Some(id(P))).await.unwrap()),
        0
    );
    c.exec("UPDATE decisions SET distil='rests',distil_from=NULL WHERE body LIKE 'One more%'")
        .await;
    worker::round(&c.app).await.unwrap();
    let shown = store::receipts(db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!(marks(shown.clone()), 1);
    // Under the reply of the person's next turn after that, not an earlier one.
    let mark = shown.iter().find(|r| r["action"] == "mark").unwrap();
    assert_eq!(mark["run_id"], Value::Null);
    let next = c.said(9, -5, false, "Next").await;
    let shown = store::receipts(db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!(
        shown.iter().find(|r| r["action"] == "mark").unwrap()["run_id"],
        serde_json::json!(next)
    );
    // However many a backlog left, each shows there: Undo is nowhere else.
    c.exec(
        "INSERT INTO entry_receipts(owner,project_id,held,action,entry_id,detail,shown_at)
         SELECT r.owner,r.project_id,r.held,r.action,r.entry_id,r.detail,r.shown_at
         FROM entry_receipts r,generate_series(1,299) WHERE r.action='mark'",
    )
    .await;
    let shown = store::receipts(db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!(marks(shown.clone()), 300);
    assert!(
        shown
            .iter()
            .filter(|r| r["action"] == "mark")
            .all(|r| r["run_id"] == serde_json::json!(next))
    );
}
