//! A clean-up of one list against a real database: which list the New chat
//! card names, the one write with everything it keeps, its refusals, and the
//! Undo of each change.
use super::*;
use store::{Act, Change, CleanUp, clean_up, fullest};

const YES: &str = "Yes, write it";

fn change(act: Act, entries: &[(i32, i32)], body: Option<&str>) -> Change {
    Change {
        act,
        entries: entries.to_vec(),
        body: body.map(Into::into),
        stream: None,
        global: false,
    }
}

impl Case {
    async fn card(&self, login: &str) -> Value {
        fullest(&self.app.db, login, Some(id(P))).await.unwrap().unwrap_or_default()
    }

    /// A decision of the owner by its text: its id, and as a clean-up names it.
    async fn named(&self, body: &str) -> (Uuid, (i32, i32)) {
        let (entry, number, revision) = sqlx::query_as(
            "SELECT d.id,n.number,d.revision FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id WHERE d.body=$1
             ORDER BY d.status='active' DESC LIMIT 1",
        )
        .bind(body)
        .fetch_one(&self.app.db)
        .await
        .unwrap();
        (entry, (number, revision))
    }

    async fn number(&self, stream: &str) -> i32 {
        self.text(&format!("SELECT number::text FROM stream_numbers WHERE stream_id='{stream}'"))
            .await
            .parse()
            .unwrap()
    }

    /// Write it from the turn in which the person said yes.
    async fn clean(&self, run: Uuid, stream: Option<i32>, changes: &[Change]) -> Api<String> {
        let sources = said_of_clean_up(&self.app.db, run).await.unwrap();
        let c = CleanUp {
            project: id(P),
            login: OWNER,
            role: "PLN",
            run,
            stream,
            changes,
        };
        clean_up(&self.app, &c, &sources).await
    }

    async fn receipt_on(&self, entry: Uuid) -> Uuid {
        sqlx::query_scalar("SELECT id FROM entry_receipts WHERE entry_id=$1 AND undone_at IS NULL")
            .bind(entry)
            .fetch_one(&self.app.db)
            .await
            .unwrap()
    }

    /// Everything a refused write must leave alone.
    async fn everything(&self) -> String {
        self.text(
            "SELECT md5(string_agg(e::text,'|' ORDER BY id))||(SELECT count(*) FROM entry_receipts)||' '
                ||(SELECT count(*) FROM entry_jobs)||' '||(SELECT count(*) FROM entry_log) FROM entries e",
        )
        .await
    }
}

/// What counts, whose, and which list goes first.
#[tokio::test]
async fn the_card_names_the_fullest_list_past_twelve() {
    let Some((_cluster, c)) = worker::start().await else {
        return;
    };
    let lines: Vec<(String, Option<f64>)> = (1..=14).map(|n| (format!("Line {n:02}"), None)).collect();
    let lines: Vec<(&str, Option<f64>)> = lines.iter().map(|(line, n)| (line.as_str(), *n)).collect();
    c.seed(S1, &lines[..12]).await;
    // Twelve is no clean-up. Neither a teammate's, a retired one, a
    // preference, a related one nor a long record that waits counts.
    c.exec(&format!(
        "INSERT INTO decisions(project_id,author,body,status,memory,stream_id) VALUES
            ('{P}','{MEMBER}','A teammate''s','active',true,'{S1}'),('{P}','{OWNER}','Out of force','obsolete',true,'{S1}');
         INSERT INTO decisions(project_id,author,body,status,stream_id,distil,distil_from) VALUES
            ('{P}','{OWNER}',E'# Long\\n\\nIt waits.','active','{S1}','waits',now());
         INSERT INTO preferences(login,project_id,body) VALUES('{OWNER}','{P}','Tables first');
         INSERT INTO decisions(id,project_id,author,body,status,memory,stream_id)
            VALUES('{F3}','{P}','{OWNER}','Of another stream','active',true,'{S2}');
         INSERT INTO decision_related(decision_id,stream_id,set_by) VALUES('{F3}','{S1}','engine')"
    ))
    .await;
    assert_eq!(c.card(OWNER).await, Value::Null);
    // The same record left as it is takes its place, and so does a mark.
    c.exec("UPDATE decisions SET distil='rests',distil_from=NULL,distil_why='separate' WHERE distil='waits'; UPDATE decisions SET later=true WHERE body='Line 01'").await;
    let own = c.card(OWNER).await;
    assert_eq!((&own["count"], &own["stream"]["name"]), (&json!(13), &json!("Own")));
    assert_eq!(own["stream"]["number"], json!(c.number(S1).await));
    assert_eq!(c.card(MEMBER).await, Value::Null);
    // The same number elsewhere: the lower stream number goes first, and the
    // whole project before both. One more in a stream is the fullest again.
    c.exec(&format!(
        "INSERT INTO decisions(project_id,author,body,status,memory,stream_id)
            SELECT '{P}','{OWNER}','Other '||n,'active',true,'{S2}' FROM generate_series(1,12) n"
    ))
    .await;
    let first = if c.number(S1).await < c.number(S2).await { "Own" } else { "Other" };
    assert_eq!(c.card(OWNER).await["stream"]["name"], first);
    c.exec(&format!(
        "INSERT INTO decisions(project_id,author,body,status,memory)
            SELECT '{P}','{OWNER}','Whole '||n,'active',true FROM generate_series(1,13) n"
    ))
    .await;
    assert_eq!(c.card(OWNER).await, json!({"stream": null, "count": 13}));
    c.seed(S2, &[("One more", None)]).await;
    assert_eq!(c.card(OWNER).await["stream"]["name"], "Other");
    // No memory of it: with the lists short again there is no card.
    c.exec("UPDATE decisions SET status='obsolete' WHERE body LIKE 'Other%' OR body LIKE 'Whole%' OR body='Line 02'").await;
    assert_eq!(c.card(OWNER).await, Value::Null);
}

#[tokio::test]
async fn one_write_makes_every_change_or_none() {
    let Some((_cluster, c)) = worker::start().await else {
        return;
    };
    let db = &c.app.db;
    let (own, other) = (c.number(S1).await, c.number(S2).await);
    let earlier = c.said(1, 900, false, "Amounts in euros").await;
    c.seed(
        S1,
        &[
            ("Reword me", Some(0.3)),
            ("Euros one", Some(0.4)),
            ("Euros two", Some(0.8)),
            ("Euros three", Some(0.5)),
            ("Retire me", None),
            ("Short replies", None),
            ("Belongs elsewhere", None),
            ("Put off", None),
            ("Stays", None),
        ],
    )
    .await;
    c.seed(S2, &[("Of the other stream", None)]).await;
    c.exec(&format!(
        "UPDATE decisions SET sources='[{{\"run\":\"{earlier}\",\"message\":\"prompt:{earlier}\"}}]' WHERE body LIKE 'Euros%';
         UPDATE decisions SET later=true WHERE body IN ('Put off','Euros one');
         INSERT INTO decision_related(decision_id,stream_id,set_by) SELECT id,'{S2}','engine' FROM decisions
            WHERE body IN ('Euros one','Belongs elsewhere');
         INSERT INTO decisions(project_id,author,body,status,stream_id,distil,distil_from,distil_why) VALUES
            ('{P}','{OWNER}',E'# Resting\\n\\nAs it is.','active','{S1}','rests',NULL,'separate'),
            ('{P}','{OWNER}',E'# Waiting\\n\\nFor its pass.','active','{S1}','waits',now(),NULL);
         INSERT INTO decisions(project_id,author,body,status,memory,stream_id) VALUES('{P}','{MEMBER}','Hers','active',true,'{S1}');
         INSERT INTO feature_decisions(feature_id,decision_id) SELECT '{F1}',id FROM decisions WHERE body LIKE '# Resting%'"
    ))
    .await;
    let asked = c.said(7, 300, false, &format!("$decisions-maintenance Stream #{own} · Own")).await;
    let yes = c.said(7, 100, true, YES).await;

    // Refused as a whole, and the one it is about is named.
    let (reword, retire) = (c.named("Reword me").await.1, c.named("Retire me").await.1);
    let (resting, waiting) = (c.named("# Resting\n\nAs it is.").await.1, c.named("# Waiting\n\nFor its pass.").await.1);
    let (hers, others) = (c.named("Hers").await.1, c.named("Of the other stream").await.1);
    let long = "x".repeat(281);
    let before = c.everything().await;
    for (bad, says) in [
        (change(Act::Retire, &[(retire.0, retire.1 - 1)], None), format!("Decision #{} changed since", retire.0)),
        (change(Act::Retire, &[hers], None), format!("Decision #{} is not one of your person's", hers.0)),
        (change(Act::Retire, &[others], None), format!("Decision #{} is not in the list", others.0)),
        (change(Act::Reword, &[resting], Some("Short")), format!("Decision #{} is a long record. It can", resting.0)),
        (change(Act::Combine, &[resting, retire], Some("Short")), format!("Decision #{} is a long record. It can", resting.0)),
        (change(Act::Retire, &[waiting], None), format!("Decision #{} is a long record that waits", waiting.0)),
        (change(Act::Reword, &[retire], Some(&long)), "has 281 characters".into()),
        (change(Act::Reword, &[reword], Some("Twice")), format!("Decision #{} is in two places", reword.0)),
        (change(Act::LiftMark, &[retire], None), format!("Decision #{} has no mark", retire.0)),
        (change(Act::Combine, &[retire], Some("Alone")), "two or more".into()),
    ] {
        let why = c.clean(yes, Some(own), &[change(Act::Reword, &[reword], Some("Reworded")), bad]).await.unwrap_err().1;
        assert!(why.contains(&says) && why.ends_with("Nothing is written."), "{why}");
    }
    // One of a stream in a clean-up of the whole project.
    let why = c.clean(yes, None, &[change(Act::Retire, &[retire], None)]).await.unwrap_err().1;
    assert!(why.contains(&format!("Decision #{} is not in the list you named, the whole project", retire.0)), "{why}");
    assert_eq!(c.everything().await, before);

    // All of it in one call.
    let mut was = std::collections::HashMap::new();
    for body in ["Reword me", "Euros one", "Euros two", "Euros three", "Retire me", "Short replies", "Belongs elsewhere", "Put off", "Stays"] {
        was.insert(body, c.named(body).await);
    }
    let n = |body: &str| was[body].1;
    let answer = c
        .clean(
            yes,
            Some(own),
            &[
                change(Act::Reword, &[n("Reword me")], Some("Reworded\n  on one line")),
                change(Act::Combine, &[n("Euros one"), n("Euros two"), n("Euros three")], Some("Amounts in euros")),
                change(Act::Retire, &[n("Retire me"), resting], None),
                change(Act::Preference, &[n("Short replies")], None),
                Change { stream: Some(other), ..change(Act::Move, &[n("Belongs elsewhere")], None) },
                change(Act::LiftMark, &[n("Put off")], None),
            ],
        )
        .await
        .unwrap();
    assert!(answer.contains("10 → 4"), "{answer}");
    let state = async |body: &str| c.state(was[body].0).await;
    assert_eq!(c.in_force(Some(S1)).await.len(), 5, "the four and the record that waits");
    let (reworded, _) = c.named("Reworded on one line").await;
    let (combined, (number, _)) = c.named("Amounts in euros").await;
    assert!(answer.contains(&format!("Decision #{number} in place of")), "{answer}");
    assert_eq!(c.state(reworded).await, "current hand 51");
    assert_eq!(c.state(combined).await, "current hand 51", "a mark only where all had it");
    for body in ["Euros one", "Euros two", "Euros three"] {
        assert!(state(body).await.starts_with("edited"), "{}", state(body).await);
        assert_eq!(c.text(&format!("SELECT right(replaced_by::text,12) FROM decisions WHERE id='{}'", was[body].0)).await, combined.to_string()[24..]);
    }
    assert!(state("Retire me").await.starts_with("retired"));
    assert_eq!(state("Stays").await, "current 51");
    assert_eq!(state("Put off").await, "current hand 51");
    // Moved, it has no related streams. Combined, it has those of all.
    assert_eq!(state("Belongs elsewhere").await, "current hand 52");
    let related = async |entry: Uuid| c.text(&format!("SELECT count(*)::text FROM decision_related WHERE decision_id='{entry}' AND removed_by IS NULL")).await;
    assert_eq!((related(was["Belongs elsewhere"].0).await, related(combined).await), ("0".into(), "1".into()));
    assert_eq!(
        c.text(&format!("SELECT project_id::text||body FROM preferences WHERE login='{OWNER}' AND retired_at IS NULL")).await,
        format!("{P}Short replies")
    );
    // The evidence of all three and the yes, not the line the card sent.
    let e = c.entry(combined).await;
    assert_eq!(e.impact, Some(0.8));
    let messages: Vec<_> = e.sources.iter().map(|s| s.run).collect();
    assert_eq!(messages, [earlier, yes]);
    assert!(!messages.contains(&asked));
    // No pass, now or later.
    assert_eq!(c.text("SELECT count(*)::text FROM entry_jobs").await, "0");
    // One clean-up: a receipt for each change, under the reply of this chat.
    let receipts = store::receipts(db, OWNER, Some(id(P))).await.unwrap();
    assert_eq!(receipts.len(), 7);
    for r in &receipts {
        assert_eq!((&r["clean_up"]["before"], &r["clean_up"]["after"]), (&json!(10), &json!(4)));
        assert_eq!(r["run_id"], json!(yes));
        assert_eq!(r["clean_up"]["id"], receipts[0]["clean_up"]["id"]);
    }

    // Undo of each, as a receipt says it.
    for (body, entry, back) in [
        ("Reword me", reworded, "current hand 51"),
        ("Euros one", combined, "current hand later 51"),
        ("Retire me", was["Retire me"].0, "current hand 51"),
        ("Belongs elsewhere", was["Belongs elsewhere"].0, "current hand 51"),
        ("Put off", was["Put off"].0, "current hand later 51"),
    ] {
        let receipt = c.receipt_on(entry).await;
        store::undo(&c.app, OWNER, receipt).await.unwrap();
        assert_eq!(state(body).await, back, "{body}");
    }
    assert_eq!(related(was["Belongs elsewhere"].0).await, "1", "related to where it had moved, as before");
    assert!(c.state(combined).await.starts_with("undone"));
    let (preference, project) = sqlx::query_as::<_, (Uuid, Uuid)>("SELECT id,project_id FROM preferences WHERE body='Short replies'")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(project, id(P));
    store::undo(&c.app, OWNER, c.receipt_on(preference).await).await.unwrap();
    assert_eq!(state("Short replies").await, "current hand 51");
    // A record retired comes back long, still left as it is, on its card.
    let (record, _) = c.named("# Resting\n\nAs it is.").await;
    store::undo(&c.app, OWNER, c.receipt_on(record).await).await.unwrap();
    assert_eq!(c.text(&format!("SELECT status||distil FROM decisions WHERE id='{record}'")).await, "activerests");
    assert_eq!(c.cards(record).await, "f1");
    assert_eq!(c.in_force(Some(S1)).await.len(), 11);
}

/// The whole project's list, and a list that is full where one moves to.
#[tokio::test]
async fn what_moves_in_makes_room_there() {
    let Some((_cluster, c)) = worker::start().await else {
        return;
    };
    c.exec("UPDATE decision_settings SET entry_limit=5").await;
    c.seed(S1, &[("A", Some(0.1)), ("B", Some(0.5)), ("C", Some(0.5)), ("D", Some(0.5)), ("E", Some(0.5))]).await;
    c.exec(&format!(
        "INSERT INTO decisions(project_id,author,body,status,memory) VALUES('{P}','{OWNER}','Of one area','active',true),
            ('{P}','{OWNER}','Wordy','active',true)"
    ))
    .await;
    c.said(3, 300, false, "$decisions-maintenance the whole project").await;
    let yes = c.said(3, 100, true, YES).await;
    let ((moved, area), (_, wordy)) = (c.named("Of one area").await, c.named("Wordy").await);
    let changes = [
        change(Act::Reword, &[wordy], Some("Brief")),
        Change { stream: Some(c.number(S1).await), ..change(Act::Move, &[area], Some("Of this area")) },
    ];
    c.clean(yes, None, &changes).await.unwrap();
    assert_eq!(c.in_force(None).await, ["Brief"]);
    let now = c.in_force(Some(S1)).await;
    assert_eq!(now.len(), 5);
    assert!(now.contains(&"Of this area".to_owned()) && !now.contains(&"A".to_owned()), "{now:?}");
    assert_eq!(c.text("SELECT string_agg(action,',' ORDER BY action) FROM entry_receipts").await, "left,moved,reworded");
    // Its new text is undone with the move.
    let (now, _) = c.named("Of this area").await;
    store::undo(&c.app, OWNER, c.receipt_on(now).await).await.unwrap();
    assert_eq!(c.state(moved).await, "current hand");
}
