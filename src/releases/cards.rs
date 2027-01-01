//! What a published release means for the Roadmap: a card whose whole spec is
//! built and whose merged work is in the released commit ships with it. One
//! with a part left stays open and names the release that has the rest
//! (`delivery::card` writes what each delivery left). The release never waits
//! for this: what did not work out is for the next one.
use super::worker::Work;
use crate::{
    changes::What,
    github::broker::Read,
    planner_records,
    runner::{follow, keep},
};
use anyhow::Result;
use sqlx::{FromRow, types::Json};
use std::{collections::BTreeMap, path::Path, time::Duration};
use uuid::Uuid;

/// The longest the end of a release takes for this.
const MOST: Duration = Duration::from_secs(30);

#[derive(serde::Deserialize)]
struct Pull {
    number: i32,
    merged: bool,
    /// None where someone merged it on GitHub without the app's part.
    sha: Option<String>,
}

/// One delivery of an open card.
#[derive(FromRow)]
struct Delivery {
    run_id: Uuid,
    feature_id: Uuid,
    /// It is the card's last one, and says that the spec is built.
    whole: bool,
    latest: bool,
    /// An earlier release has it.
    released: bool,
    /// Without a pull request of its own it holds nothing up: later work in
    /// its chat has it, or a person closed its pull request or its chat.
    over: bool,
    empty: bool,
    base: Option<String>,
    tree: Option<String>,
    pulls: Json<Vec<Pull>>,
    judge: String,
}

const DELIVERIES: &str = "SELECT k.run_id,k.feature_id,o.run_id=k.run_id AS latest,
        o.run_id=k.run_id AND k.state IN ('asked','built') AS whole,k.release_id IS NOT NULL AS released,r.diff='' AS empty,
        delivery_over(k.run_id) AS over,
        r.delivery#>>'{rounds,-1,base}' AS base,r.delivery#>>'{rounds,-1,tree}' AS tree,
        CASE WHEN r.delivery->>'planner' IS NULL OR r.delivery->>'agreed'='true' THEN 'REV' ELSE 'PLN' END AS judge,
        -- A closed one was given up.
        (SELECT coalesce(jsonb_agg(jsonb_build_object('number',p.number,'sha',m.merge_sha,
                'merged',p.state='merged' OR m.id IS NOT NULL)),'[]')
         FROM delivery_pulls(k.run_id) p LEFT JOIN merges m ON m.pull_request=p.id AND m.state='merged'
         WHERE (p.state<>'closed' OR m.id IS NOT NULL)
           AND lower(p.repository)=lower($2)) AS pulls
     FROM delivery_cards k JOIN runs r ON r.id=k.run_id JOIN features f ON f.id=k.feature_id
     JOIN open_cards o ON o.feature_id=k.feature_id AND o.state<>'kept'
     WHERE f.project_id=$1 AND f.status NOT IN ('shipped','retired') AND r.status='verified'
       AND k.state IN ('asked','built','kept','left')";

impl Work {
    pub(super) async fn ship_cards(&self) {
        let done = match tokio::time::timeout(MOST, self.settle_cards()).await {
            Ok(done) => done,
            Err(_) => Err(anyhow::anyhow!("it took too long")),
        };
        match done {
            Ok(line) => self.log(&line),
            Err(e) => {
                eprintln!("A release could not ship its cards: {e:#}");
                self.log("\nThe Roadmap was not updated. The next release does it.\n");
            }
        }
    }

    async fn settle_cards(&self) -> Result<String> {
        let Some(commit) = self.row.commit_id.as_deref() else {
            return Ok(String::new());
        };
        let found = sqlx::query_as::<_, Delivery>(DELIVERIES)
            .bind(self.row.project_id)
            .bind(&self.row.repository)
            .fetch_all(&self.app.db)
            .await?;
        let mut cards: BTreeMap<Uuid, (Vec<Uuid>, bool, Option<Delivery>)> = BTreeMap::new();
        for delivery in found {
            let inside = delivery.released || self.has(commit, &delivery).await;
            let (has, all, whole) = cards
                .entry(delivery.feature_id)
                .or_insert_with(|| (Vec::new(), true, None));
            if inside {
                has.extend((!delivery.released).then_some(delivery.run_id));
            } else if delivery.latest || !delivery.pulls.is_empty() || !delivery.over {
                *all = false;
            }
            if delivery.whole {
                *whole = Some(delivery);
            }
        }

        let mut tx = self.app.db.begin().await?;
        sqlx::query("SELECT FROM projects WHERE id=$1 FOR UPDATE")
            .bind(self.row.project_id)
            .execute(&mut *tx)
            .await?;
        let (mut shipped, mut open) = (Vec::new(), Vec::new());
        for (feature, (has, all, whole)) in cards {
            let marked =
                sqlx::query("UPDATE delivery_cards SET release_id=$2 WHERE run_id=ANY($1)")
                    .bind(&has)
                    .bind(self.row.id)
                    .execute(&mut *tx)
                    .await?;
            let ships = match whole.filter(|_| all) {
                Some(last) => self.ship(&mut tx, &last).await?,
                None => false,
            };
            if ships {
                shipped.push(feature);
            } else if marked.rows_affected() > 0 {
                open.push(feature);
            }
        }
        // From the first release on, releases answer this question.
        sqlx::query(
            "UPDATE delivery_cards k SET state='built' FROM features f
             WHERE f.id=k.feature_id AND f.project_id=$1 AND k.state='asked'",
        )
        .bind(self.row.project_id)
        .execute(&mut *tx)
        .await?;
        planner_records::changed(&mut tx, self.row.project_id).await?;
        let named = "SELECT string_agg('#'||number,', ' ORDER BY number) FROM feature_numbers WHERE feature_id=ANY($1)";
        let mut lines = String::new();
        for (what, features) in [("Shipped with it", shipped), ("In it in part", open)] {
            let numbers: Option<String> = sqlx::query_scalar(named)
                .bind(features)
                .fetch_one(&mut *tx)
                .await?;
            if let Some(numbers) = numbers {
                lines += &format!("\n{what}: Feature {numbers}\n");
            }
        }
        tx.commit().await?;
        self.app.changed_in(What::project(self.row.project_id));
        Ok(lines)
    }

    /// Ship the card this delivery finished, unless that changed meanwhile or
    /// more work on it is under way. `card_waits` says the same on the card.
    async fn ship(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        last: &Delivery,
    ) -> Result<bool> {
        let still = sqlx::query(
            "UPDATE delivery_cards k SET state='shipped',release_id=$2 FROM features f
             WHERE k.run_id=$1 AND k.state IN ('asked','built') AND f.id=k.feature_id
               AND f.status NOT IN ('shipped','retired') AND EXISTS(SELECT FROM open_cards o WHERE o.run_id=k.run_id)
               AND card_under_way(f.id) IS NULL",
        )
        .bind(last.run_id)
        .bind(self.row.id)
        .execute(&mut **tx)
        .await?;
        if still.rows_affected() == 0 {
            return Ok(false);
        }
        planner_records::move_card(tx, last.run_id, &last.judge, last.feature_id, "shipped")
            .await?;
        Ok(true)
    }

    /// Whether the released commit has all of this delivery. Unsure is no.
    async fn has(&self, commit: &str, delivery: &Delivery) -> bool {
        let repo = Path::new(&self.row.path);
        if delivery.pulls.is_empty() {
            return delivery.empty || self.landed(repo, commit, delivery).await;
        }
        for pull in &delivery.pulls.0 {
            if !pull.merged {
                return false;
            }
            let sha = match &pull.sha {
                Some(sha) => Some(sha.clone()),
                None => self.merge_commit(pull.number).await,
            };
            let inside = match sha {
                Some(sha) => follow::ancestor(repo, &sha, commit).await.unwrap_or(false),
                None => false,
            };
            if !inside && !self.landed(repo, commit, delivery).await {
                return false;
            }
        }
        true
    }

    /// The approved files are a commit of the release's history: someone
    /// merged them by hand.
    async fn landed(&self, repo: &Path, commit: &str, delivery: &Delivery) -> bool {
        let (Some(base), Some(tree)) = (&delivery.base, &delivery.tree) else {
            return false;
        };
        let found = keep::landed(repo, &[commit.to_owned()], base, tree).await;
        matches!(found, Ok(Some(_)))
    }

    async fn merge_commit(&self, number: i32) -> Option<String> {
        let pull = self.repo().get(Read::Pull(number)).await.ok()?;
        let sha = pull["merge_commit_sha"].as_str()?;
        (sha.len() == 40 && sha.bytes().all(|c| c.is_ascii_hexdigit())).then(|| sha.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::super::worker;
    use super::*;
    use crate::{App, Config, planning, test_db::Cluster};
    use clap::Parser;
    use sqlx::PgPool;
    use std::sync::Arc;
    use tokio::sync::{broadcast, watch};

    fn app(db: PgPool, state: &Path) -> App {
        App {
            cfg: Arc::new(Config::parse_from([
                "subfloord",
                "--state",
                state.to_str().unwrap(),
            ])),
            db,
            events: broadcast::channel(4).0,
            input: Arc::default(),
            permissions: watch::channel(()).0,
            markdown: Arc::default(),
            access: Arc::new(std::sync::RwLock::new(crate::connections::Access {
                owner: "local".into(),
                host: None,
                port: None,
                operators: false,
            })),
            harness: Arc::default(),
        }
    }

    fn git(repo: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("/usr/bin/git")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(repo)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    struct Case {
        app: App,
        project: Uuid,
        chat: Uuid,
        base: String,
        repo: std::path::PathBuf,
        _home: tempfile::TempDir,
        _cluster: Cluster,
    }

    fn merged(sha: &str) -> Option<(&str, Option<&str>)> {
        Some(("merged", Some(sha)))
    }

    impl Case {
        /// A project whose repository has the commits base, one, two and after.
        async fn start() -> Option<(Self, [String; 4])> {
            let Some(cluster) = Cluster::start() else {
                eprintln!("test skipped: PostgreSQL server tools are not installed");
                return None;
            };
            let home = tempfile::tempdir().unwrap();
            let repo = home.path().join("repo");
            std::fs::create_dir(&repo).unwrap();
            git(&repo, &["init", "-q"]);
            let commits = ["base", "one", "two", "after"].map(|text| {
                std::fs::write(repo.join("file"), text).unwrap();
                git(&repo, &["add", "."]);
                git(&repo, &["commit", "-qm", text]);
                git(&repo, &["rev-parse", "HEAD"])
            });
            let db = cluster.pool("postgres").await;
            sqlx::migrate!().run(&db).await.unwrap();
            let (project, chat): (Uuid, Uuid) = sqlx::query_as(
                "WITH o AS (INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING),
                    p AS (INSERT INTO projects(path,name,mode,dev,verify) VALUES($1,'p','small','Local','') RETURNING id,machine_id),
                    m AS (INSERT INTO members(project_id,login,role) SELECT id,'local','admin' FROM p),
                    e AS (INSERT INTO project_environments(project_id,machine_id) SELECT id,machine_id FROM p)
                 INSERT INTO conversations(project_id,owner_login,title,role) SELECT id,'local','x','DEV' FROM p
                 RETURNING project_id,id",
            )
            .bind(repo.to_str().unwrap())
            .fetch_one(&db)
            .await
            .unwrap();
            let case = Self {
                app: app(db, home.path()),
                project,
                chat,
                base: commits[0].clone(),
                repo,
                _home: home,
                _cluster: cluster,
            };
            Some((case, commits))
        }

        /// Another chat; what comes next is its work.
        async fn other_chat(&mut self) -> Uuid {
            self.chat = sqlx::query_scalar(
                "INSERT INTO conversations(project_id,owner_login,title,role) VALUES($1,'local','x','DEV') RETURNING id",
            )
            .bind(self.project)
            .fetch_one(&self.app.db)
            .await
            .unwrap();
            self.chat
        }

        /// The part of the migration that goes over existing rows.
        async fn update(&self) {
            let update = include_str!("../../migrations/0183_card_ships_with_spec.sql")
                .split_once("-- Questions that no longer apply go.")
                .unwrap()
                .1;
            self.sql(&format!("--{update}")).await;
        }

        async fn conclude(&self, card: Uuid) {
            self.sql(&format!(
                "UPDATE runs SET delivery=delivery||'{{\"conclusion\":{{}}}}' WHERE feature_id='{card}'"
            ))
            .await;
        }

        async fn sql(&self, sql: &str) {
            sqlx::raw_sql(sql).execute(&self.app.db).await.unwrap();
        }

        async fn card(&self, title: &str) -> Uuid {
            sqlx::query_scalar(
                "INSERT INTO features(project_id,title,status) VALUES($1,$2,'in_progress') RETURNING id",
            )
            .bind(self.project)
            .bind(title)
            .fetch_one(&self.app.db)
            .await
            .unwrap()
        }

        /// Approved work on a card. `pull`: its pull request's state and merge commit.
        async fn delivery(
            &self,
            card: Uuid,
            state: &str,
            tree: &str,
            pull: Option<(&str, Option<&str>)>,
        ) {
            let run: Uuid = sqlx::query_scalar(
                "INSERT INTO runs(conversation_id,feature_id,kind,prompt,dev,verify,status,diff,delivery)
                 VALUES($1,$2,'build','x','true','true','verified','diff',
                    jsonb_build_object('rounds',jsonb_build_array(jsonb_build_object('base',$3::text,'tree',$4::text))))
                 RETURNING id",
            )
            .bind(self.chat)
            .bind(card)
            .bind(&self.base)
            .bind(tree)
            .fetch_one(&self.app.db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO delivery_cards(run_id,feature_id,state,remaining) VALUES($1,$2,$3,$4)",
            )
            .bind(run)
            .bind(card)
            .bind(state)
            .bind((state == "left").then_some("Export"))
            .execute(&self.app.db)
            .await
            .unwrap();
            let Some((state, sha)) = pull else { return };
            let hex = "a".repeat(40);
            let (pull, number): (Uuid, i32) = sqlx::query_as(
                "INSERT INTO pull_requests(project_id,run_id,repository,number,branch,base_sha,head_sha,pushed_tree,state,draft,opened_by)
                 SELECT $1,$2,'Example/Calculator',n,'sf/'||n,$3,$3,$3,$4,false,'local'
                 FROM (SELECT count(*)::int+1 AS n FROM pull_requests) x RETURNING id,number",
            )
            .bind(self.project)
            .bind(run)
            .bind(&hex)
            .bind(state)
            .fetch_one(&self.app.db)
            .await
            .unwrap();
            assert!(number > 0);
            let Some(sha) = sha else { return };
            sqlx::query(
                "WITH g AS (INSERT INTO merge_grants(project_id,kind,pr_id,repository,granted_by,via)
                    VALUES($1,'pr',$2,'example/calculator','local','button') RETURNING id)
                 INSERT INTO merges(pull_request,project_id,grant_id,head_sha,tree,ci,state,merge_sha,merged_at)
                 SELECT $2,$1,id,$3,$3,'off','merged',$4,now() FROM g",
            )
            .bind(self.project)
            .bind(pull)
            .bind(&hex)
            .bind(sha)
            .execute(&self.app.db)
            .await
            .unwrap();
        }

        async fn publish(&self, version: &str, commit: &str) -> String {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO releases(project_id,login,version,notes,prerelease,repository,status,step,commit_id)
                 VALUES($1,'local',$2,'',false,'example/calculator','running','done',$3) RETURNING id",
            )
            .bind(self.project)
            .bind(version)
            .bind(commit)
            .fetch_one(&self.app.db)
            .await
            .unwrap();
            let work = worker::load(&self.app, id).await.unwrap().unwrap();
            let line = work.settle_cards().await.unwrap();
            self.sql(&format!(
                "UPDATE releases SET status='published' WHERE id='{id}'"
            ))
            .await;
            line
        }

        /// Where a card stands: its column, what its last delivery says, and its release.
        async fn stands(&self, card: Uuid) -> (String, String, Option<String>) {
            sqlx::query_as(
                "SELECT f.status,(SELECT state FROM delivery_cards k WHERE k.feature_id=f.id
                    ORDER BY created_at DESC LIMIT 1),card_release(f.id)->>'version' FROM features f WHERE id=$1",
            )
            .bind(card)
            .fetch_one(&self.app.db)
            .await
            .unwrap()
        }

        async fn moves(&self, card: Uuid, to: &str) {
            let mut tx = self.app.db.begin().await.unwrap();
            let title: String = sqlx::query_scalar("SELECT title FROM features WHERE id=$1")
                .bind(card)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
            let revision: i32 = sqlx::query_scalar("SELECT revision FROM features WHERE id=$1")
                .bind(card)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
            let feature = serde_json::from_value(
                serde_json::json!({"id":card,"revision":revision,"title":title,
                "summary":"","criteria":"","stream_id":null,"status":to,"blockers":[],"decisions":[]}),
            );
            let saved = planning::save_feature_in(&mut tx, self.project, feature.unwrap()).await;
            assert!(saved.is_ok());
            tx.commit().await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_release_ships_whole_cards_with_all_their_merged_work_in_it() {
        let Some((c, [_, one, two, after])) = Case::start().await else {
            return;
        };
        let (chat, elsewhere) = (c.chat, "b".repeat(40));
        let tree_one = git(&c.repo, &["rev-parse", &format!("{one}^{{tree}}")]);

        let whole = c.card("Two builds cover it").await;
        c.delivery(whole, "left", &elsewhere, merged(&one)).await;
        c.delivery(whole, "built", &elsewhere, merged(&two)).await;
        let part = c.card("A part is left").await;
        c.delivery(part, "left", &elsewhere, merged(&one)).await;
        let later = c.card("Merged after it").await;
        c.delivery(later, "built", &elsewhere, merged(&after)).await;
        let open = c.card("Its first part is not merged").await;
        c.delivery(open, "left", &elsewhere, Some(("open", None)))
            .await;
        c.delivery(open, "built", &elsewhere, merged(&two)).await;
        let over = c.card("Its first try was given up").await;
        c.delivery(over, "left", &elsewhere, Some(("closed", None)))
            .await;
        c.delivery(over, "built", &elsewhere, merged(&two)).await;
        let by_hand = c.card("Merged by hand").await;
        c.delivery(by_hand, "built", &tree_one, None).await;
        let kept = c.card("The person keeps it open").await;
        c.delivery(kept, "kept", &elsewhere, merged(&one)).await;
        let parked = c.card("The person moved it").await;
        c.delivery(parked, "built", &elsewhere, merged(&one)).await;
        c.moves(parked, "next").await;
        let asked = c.card("Asked before the first release").await;
        c.delivery(asked, "asked", &elsewhere, merged(&one)).await;
        let asks = c.card("Asked, and not in it").await;
        c.delivery(asks, "asked", &elsewhere, merged(&after)).await;
        let more = c.card("More is under way").await;
        c.delivery(more, "built", &elsewhere, merged(&one)).await;
        c.sql(&format!(
            "INSERT INTO runs(conversation_id,feature_id,kind,prompt,dev,verify,status,delivery)
             VALUES('{chat}','{more}','build','x','true','true','queued','{{}}')"
        ))
        .await;

        let line = c.publish("1.0.0", &two).await;
        assert!(
            line.contains("Shipped with it: Feature #1, #5, #6, #9\n"),
            "{line}"
        );
        let is = |status: &str, state: &str, release: Option<&str>| {
            (
                status.to_owned(),
                state.to_owned(),
                release.map(str::to_owned),
            )
        };
        for card in [whole, over, by_hand, asked] {
            assert_eq!(
                c.stands(card).await,
                is("shipped", "shipped", Some("1.0.0"))
            );
        }
        assert_eq!(
            c.stands(part).await,
            is("in_progress", "left", Some("1.0.0"))
        );
        assert_eq!(c.stands(later).await, is("in_progress", "built", None));
        assert_eq!(
            c.stands(open).await,
            is("in_progress", "built", Some("1.0.0"))
        );
        assert_eq!(c.stands(kept).await, is("in_progress", "kept", None));
        assert_eq!(c.stands(parked).await, is("next", "settled", None));
        assert_eq!(
            c.stands(more).await,
            is("in_progress", "built", Some("1.0.0"))
        );
        // Releases answer the question from now on.
        assert_eq!(c.stands(asks).await, is("in_progress", "built", None));

        // The next one has the rest. What the person took back stays there.
        c.moves(whole, "in_progress").await;
        c.sql(&format!(
            "UPDATE runs SET status='verified' WHERE feature_id='{more}'"
        ))
        .await;
        c.publish("1.1.0", &after).await;
        assert_eq!(
            c.stands(later).await,
            is("shipped", "shipped", Some("1.1.0"))
        );
        assert_eq!(
            c.stands(asks).await,
            is("shipped", "shipped", Some("1.1.0"))
        );
        assert_eq!(c.stands(whole).await, is("in_progress", "settled", None));
        assert_eq!(
            c.stands(part).await,
            is("in_progress", "left", Some("1.0.0"))
        );
        assert_eq!(
            c.stands(more).await,
            is("shipped", "shipped", Some("1.1.0"))
        );
    }

    #[tokio::test]
    async fn the_update_leaves_what_was_said_before_a_quick_fix_asked() {
        let Some((c, [_, one, ..])) = Case::start().await else {
            return;
        };
        let elsewhere = "b".repeat(40);
        let mut cards = Vec::new();
        for state in ["asked", "left", "kept"] {
            let card = c.card(state).await;
            c.delivery(card, state, &elsewhere, merged(&one)).await;
            c.conclude(card).await;
            c.delivery(card, "asked", &elsewhere, None).await;
            cards.push(card);
        }
        let only = c.card("Only a quick fix").await;
        c.delivery(only, "asked", &elsewhere, None).await;
        let open = async || -> String {
            sqlx::query_scalar(
                "SELECT string_agg(k.state,',' ORDER BY f.number) FROM open_cards k JOIN feature_numbers f USING(feature_id)",
            )
            .fetch_one(&c.app.db)
            .await
            .unwrap()
        };
        assert_eq!(open().await, "asked,asked,asked,asked");
        c.update().await;
        assert_eq!(open().await, "asked,left,kept");

        // Reopened work that was cancelled hides nothing either.
        c.delivery(cards[1], "built", &elsewhere, None).await;
        c.sql("UPDATE runs SET status='cancelled' WHERE id=(SELECT run_id FROM delivery_cards ORDER BY created_at DESC LIMIT 1)")
            .await;
        assert_eq!(open().await, "asked,left,kept");

        // With releases, the next one ships what is whole.
        c.sql(&format!(
            "INSERT INTO releases(project_id,login,version,notes,prerelease,repository,status,step)
             VALUES('{}','local','0.9.0','',false,'example/calculator','published','done')",
            c.project
        ))
        .await;
        c.update().await;
        assert_eq!(open().await, "built,left,kept");
        c.publish("1.0.0", &one).await;
        assert_eq!(c.stands(cards[0]).await.0, "shipped");
        assert_eq!(c.stands(cards[1]).await.0, "in_progress");
        assert_eq!(c.stands(cards[2]).await.0, "in_progress");
    }

    #[tokio::test]
    async fn an_earlier_part_without_a_pull_request_holds_the_card_until_it_is_given_up() {
        let Some((mut c, [_, one, ..])) = Case::start().await else {
            return;
        };
        let elsewhere = "b".repeat(40);
        let again = c.card("Its chat went on and has it").await;
        c.delivery(again, "left", &elsewhere, None).await;
        c.delivery(again, "built", &elsewhere, merged(&one)).await;
        let mut held = Vec::new();
        for title in ["Waits", "Its chat closed by itself", "Closed by the person"] {
            let card = c.card(title).await;
            let first = c.other_chat().await;
            c.delivery(card, "left", &elsewhere, None).await;
            c.other_chat().await;
            c.delivery(card, "built", &elsewhere, merged(&one)).await;
            held.push((card, first));
        }
        for ((_, chat), auto) in held[1..].iter().zip([true, false]) {
            c.sql(&format!(
                "UPDATE conversations SET closed_at=now(),auto_close={auto} WHERE id='{chat}'"
            ))
            .await;
        }
        c.publish("1.0.0", &one).await;
        assert_eq!(c.stands(again).await.0, "shipped");
        assert_eq!(c.stands(held[0].0).await.0, "in_progress");
        assert_eq!(c.stands(held[1].0).await.0, "in_progress");
        assert_eq!(c.stands(held[2].0).await.0, "shipped");
        // Cancelled work is given up too.
        c.sql(&format!(
            "UPDATE runs SET status='cancelled' WHERE conversation_id='{}'",
            held[0].1
        ))
        .await;
        c.publish("1.1.0", &one).await;
        assert_eq!(c.stands(held[0].0).await.0, "shipped");
    }

    #[tokio::test]
    async fn a_built_card_says_what_keeps_it_out_of_the_next_release() {
        let Some((mut c, [_, one, ..])) = Case::start().await else {
            return;
        };
        let elsewhere = "b".repeat(40);
        let mut cards = Vec::new();
        for pull in [None, Some(("open", None))] {
            let card = c.card("In parts").await;
            let first = c.other_chat().await;
            c.delivery(card, "left", &elsewhere, pull).await;
            c.other_chat().await;
            c.delivery(card, "built", &elsewhere, merged(&one)).await;
            cards.push((card, first));
        }
        let [(quiet, chat), (pulled, _)] = cards[..] else {
            unreachable!()
        };
        let waits = async |card: Uuid, viewer: &str| -> Option<serde_json::Value> {
            sqlx::query_scalar("SELECT card_waits($1,$2)")
                .bind(card)
                .bind(viewer)
                .fetch_one(&c.app.db)
                .await
                .unwrap()
        };
        // A release that holds the card leaves the reason where it was.
        c.publish("1.0.0", &one).await;
        assert_eq!(c.stands(quiet).await.0, "in_progress");
        let said = waits(quiet, "local").await.unwrap();
        assert_eq!(
            said["text"],
            "Waits for approved work in another chat that has no pull request"
        );
        assert_eq!(said["conversation_id"], chat.to_string());
        let said = waits(quiet, "someone").await.unwrap();
        assert!(said["conversation_id"].is_null() && said["run_id"].is_null());
        let said = waits(pulled, "local").await.unwrap();
        let number = said["url"].as_str().unwrap().rsplit('/').next().unwrap();
        assert_eq!(
            said["text"],
            format!("Waits for PR #{number}, not merged yet")
        );

        // It clears by itself, and then says what else is in the way.
        c.sql("UPDATE pull_requests SET state='merged'").await;
        assert_eq!(waits(pulled, "local").await, None);
        c.sql(&format!(
            "UPDATE conversations SET closed_at=now(),auto_close=false WHERE id='{chat}'"
        ))
        .await;
        assert_eq!(waits(quiet, "local").await, None);
        c.sql(&format!(
            "INSERT INTO runs(conversation_id,feature_id,kind,prompt,dev,verify,status,delivery)
             VALUES('{}','{quiet}','build','x','true','true','queued','{{}}')",
            c.chat
        ))
        .await;
        assert_eq!(
            waits(quiet, "local").await.unwrap()["text"],
            "Waits for other work on it that is not finished"
        );
    }

    #[tokio::test]
    async fn a_card_waits_for_newer_work_that_is_paused_or_asks() {
        let Some((mut c, [_, one, ..])) = Case::start().await else {
            return;
        };
        let elsewhere = "b".repeat(40);
        let mut cards = Vec::new();
        for (set, answered, ships) in [
            ("resume_at=now()+interval '1 hour'", false, false),
            ("question='Which?'", false, false),
            ("question='Which?'", true, true),
            (
                "question='Go on?',delivery='{\"stage\":\"escalated\"}'",
                true,
                false,
            ),
            ("question='Which?',question_set_aside=true", false, true),
            (
                "resume_at=now()+interval '1 hour',cancel_requested=true",
                false,
                true,
            ),
            ("progress='Stopped'", false, true),
        ] {
            let card = c.card(set).await;
            c.other_chat().await;
            c.delivery(card, "built", &elsewhere, merged(&one)).await;
            let chat = c.other_chat().await;
            c.sql(&format!(
                "INSERT INTO runs(conversation_id,feature_id,kind,prompt,dev,verify,status,delivery)
                 VALUES('{chat}','{card}','sprint','x','true','true','blocked','{{}}')"
            ))
            .await;
            c.sql(&format!(
                "UPDATE runs SET {set} WHERE conversation_id='{chat}'"
            ))
            .await;
            if answered {
                c.sql(&format!(
                    "INSERT INTO runs(conversation_id,kind,prompt,dev,verify,status)
                     VALUES('{chat}','ask','x','true','true','complete')"
                ))
                .await;
            }
            cards.push((set, card, ships));
        }
        c.publish("1.0.0", &one).await;
        for (set, card, ships) in cards {
            assert_eq!(c.stands(card).await.0 == "shipped", ships, "{set}");
        }
    }
}
