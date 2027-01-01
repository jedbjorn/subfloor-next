//! One write, one answer: landed, refused, repeated, and an answer that got
//! lost, for what an agent saves with a file.
use super::*;
use crate::{
    marks::Grant,
    test_db::{Cluster, app},
};

const P: &str = "00000000-0000-0000-0000-0000000000a0";
const C: &str = "00000000-0000-0000-0000-0000000000c0";
const F: &str = "00000000-0000-0000-0000-0000000000f0";
const R: &str = "00000000-0000-0000-0000-0000000000e1";
const NEXT: &str = "00000000-0000-0000-0000-0000000000e2";

fn id(text: &str) -> Uuid {
    text.parse().unwrap()
}

#[test]
fn an_answer_says_what_was_not_taken() {
    assert!(fits("four", 4, "it").is_ok());
    assert_eq!(
        fits("fünf5", 4, "the note").unwrap_err(),
        "Keep the note to 4 characters. It has 5."
    );
    assert_eq!(and("Saved.".into(), ""), "Saved.");
    assert_eq!(and("Saved.".into(), MASKED), format!("Saved. {MASKED}"));
    let all: Vec<_> = (0..12)
        .map(|n| (format!("{n}.csv"), "no image".to_owned()))
        .collect();
    let said = refused(&all);
    assert!(said.starts_with("0.csv (no image), 1.csv") && said.ends_with(", and 2 more"));
}

#[tokio::test]
async fn a_file_lands_once_and_a_lost_answer_comes_by_itself() {
    let Some(cluster) = Cluster::start() else {
        eprintln!("receipt tests skipped: PostgreSQL server tools are not installed");
        return;
    };
    let db = cluster.pool("postgres").await;
    sqlx::migrate!().run(&db).await.unwrap();
    sqlx::raw_sql(&format!(
        "ALTER TABLE projects DROP CONSTRAINT active_assignment;
         INSERT INTO operators(login) VALUES('ann');
         INSERT INTO projects(id,path,name,mode,dev,verify) VALUES('{P}','/nowhere/p','p','small','true','true');
         INSERT INTO members(project_id,login,role) VALUES('{P}','ann','admin');
         INSERT INTO features(id,project_id,title,status) VALUES('{F}','{P}','Home','next');
         INSERT INTO conversations(id,project_id,owner_login,role,title) VALUES('{C}','{P}','ann','DEV','chat');
         INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,status) VALUES('{R}','{C}','ask','x','true','true','running')"
    ))
    .execute(&db)
    .await
    .unwrap();
    let count = async |sql: &str| {
        sqlx::query_scalar::<_, i64>(sql)
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let app = app(db.clone());
    let grant = Grant::new(&app, id(R)).saves(id(R), "DEV");
    let give = async |words: &str, text: &str| {
        let path = dir.path().join("file");
        std::fs::write(&path, text).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        // As the command's queue does (`background::agent::take`).
        std::fs::remove_file(&path).unwrap();
        let words = words.split(' ').map(str::to_owned).collect();
        grant.with(words, Some(file)).await
    };

    // A file for the person.
    let publish = "output publish /tmp/x/notes.md";
    assert_eq!(
        give(publish, "# One\n").await.unwrap(),
        "Published notes.md, 6 bytes."
    );
    assert_eq!(
        give(publish, "# One\n").await.unwrap(),
        "notes.md is published already, unchanged."
    );
    assert_eq!(
        give(publish, "# Three\n").await.unwrap(),
        "Published notes.md, 8 bytes, in place of the earlier one."
    );
    for (words, text, why) in [
        (
            "output publish rates.csv",
            "1,2",
            "rates.csv is not published: it is not a standalone",
        ),
        (publish, "", "notes.md is not published: it is empty."),
        ("output send notes.md", "x", "sc output has no “send”."),
    ] {
        let said = give(words, text).await.unwrap_err();
        assert!(said.starts_with(why), "{said}");
    }
    assert_eq!(
        count("SELECT count(*) FROM outputs WHERE bytes='# Three\n'").await,
        1
    );
    assert_eq!(count("SELECT count(*) FROM outputs").await, 1);

    // The output folder is read only for work from before the command, once.
    let left = crate::outputs::prepare(dir.path(), id(R)).unwrap();
    std::fs::write(left.join("left.md"), "# Left\n").unwrap();
    std::fs::write(left.join("rates.csv"), "1,2").unwrap();
    let sweep = async || crate::outputs::publish(&app, dir.path(), id(R), "DEV").await;
    sweep().await.unwrap();
    assert!(left.join("left.md").exists());
    let moved = "UPDATE _sqlx_migrations SET installed_on=installed_on";
    let moved = [("+", "1 day"), ("-", "1 day")]
        .map(|(by, days)| format!("{moved}{by}interval '{days}' WHERE version=187"));
    sqlx::raw_sql(&moved[0]).execute(&db).await.unwrap();
    let said = sweep().await.unwrap_err().to_string();
    sqlx::raw_sql(&moved[1]).execute(&db).await.unwrap();
    assert!(
        said.starts_with("Not saved: rates.csv (it is not a standalone"),
        "{said}"
    );
    assert_eq!(
        count("SELECT count(*) FROM outputs WHERE name='left.md'").await,
        1
    );
    sqlx::raw_sql("DELETE FROM agent_notes")
        .execute(&db)
        .await
        .unwrap();

    // A result it measured.
    let save = "benchmark save search.md --feature 1";
    let one = "# Search\n\n12 ms\n";
    assert_eq!(
        give(save, one).await.unwrap(),
        "Benchmark #1 recorded: search (Feature #1)."
    );
    assert_eq!(
        give(save, one).await.unwrap(),
        "Benchmark #1 reads so already: search (Feature #1)."
    );
    let none = give("benchmark save search.md --feature 9", one).await;
    assert!(none.unwrap_err().starts_with("search is not recorded: "));
    assert_eq!(count("SELECT count(*) FROM benchmark_runs").await, 1);

    // A command stopped waiting. Its answer comes with the next one.
    let (key, late) = (Uuid::new_v4(), Uuid::new_v4());
    let answers = &grant.answers;
    answers.given(key, publish, "Published notes.md, 8 bytes.");
    answers.sent(key, answers.queue());
    std::fs::write(file(dir.path(), key), "{}").unwrap();
    assert!(answers.unread(dir.path()).is_empty());
    tokio::time::sleep(READ).await;
    assert_eq!(
        answers.unread(dir.path()),
        [format!("“{publish}”: Published notes.md, 8 bytes.")]
    );
    // An update of the person goes on in a second invocation with its own
    // queue: what the first did not read is kept, what it read is not.
    let (read, unread) = (Uuid::new_v4(), Uuid::new_v4());
    let first = answers.queue();
    for key in [read, unread] {
        answers.given(key, "sc job start", "job #1 is queued");
        answers.sent(key, first);
    }
    std::fs::write(file(dir.path(), unread), "{}").unwrap();
    answers.close(dir.path());
    answers.sent(unread, first);
    assert!(answers.unread(&dir.path().join("second")).is_empty());
    // One the turn did not live to read comes when its seat starts again,
    // once. Another role in the chat does not hear it.
    answers.given(late, save, "Benchmark #1 recorded: search.");
    answers.close(dir.path());
    grant.leave("DEV").await;
    sqlx::raw_sql(&format!(
        "UPDATE runs SET status='complete';
         INSERT INTO runs(id,conversation_id,kind,prompt,dev,verify,status) VALUES('{NEXT}','{C}','ask','x','true','true','running')"
    ))
    .execute(&db)
    .await
    .unwrap();
    assert!(due(&db, id(NEXT), "PLN", false).await.is_empty());
    let told = due(&db, id(NEXT), "DEV", false).await;
    assert_eq!(
        told,
        [format!(
            "Answers you did not get last time:\n“sc job start”: job #1 is queued\n“{save}”: Benchmark #1 recorded: search."
        )]
    );
    assert!(due(&db, id(NEXT), "DEV", false).await.is_empty());
}
