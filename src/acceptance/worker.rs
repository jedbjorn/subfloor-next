use super::{CHANGED, Head, lock, mismatch};
use crate::{
    App, environments,
    github::acceptance as github,
    loops::{AGAIN, REST},
    runner::{
        acceptance::{self, Snapshot},
        checks,
        dev::{Machine, Remote},
    },
    scheduler::LOOK,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Duration;
use tokio::sync::watch;
use uuid::Uuid;

const INTERRUPTED: &str = "The server went down three times in a row during this dev check.";
const STALE: &str = "Access, approval, GitHub or dev settings changed during the check.";

/// Reauthorize interrupted checks on the same commit. A saved drive
/// needs only the final decision, not a second run.
pub(crate) async fn recover(app: &App) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE acceptance_checks a SET crashes=n.crashes,
        finished_at=CASE WHEN n.verdict<>'again' THEN clock_timestamp() END,
        status=CASE n.verdict WHEN 'cancelled' THEN 'cancelled' WHEN 'stopped' THEN 'blocked' ELSE 'queued' END,
        detail=CASE n.verdict WHEN 'cancelled' THEN 'Cancelled.' WHEN 'stopped' THEN $1 ELSE 'Continues after a restart.' END
        FROM (SELECT x.id,v.* FROM acceptance_checks x,after_restart(x.crashes,NULL,x.cancel_requested) v
            WHERE x.status='running') n
        WHERE n.id=a.id",
    )
    .bind(INTERRUPTED)
    .execute(&app.db)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Check {
    id: Uuid,
    run_id: Uuid,
    login: String,
    project_id: Uuid,
    machine_id: Uuid,
    source: Value,
    commit_id: String,
    number: Option<i32>,
    drive: Option<sqlx::types::Json<crate::runner::drive::Receipt>>,
}

const CURRENT: &str = "SELECT a.* FROM acceptance_checks a
    JOIN acceptance_sources s USING(run_id,project_id,login,machine_id)
    WHERE a.id=$1 AND a.status='running' AND NOT a.cancel_requested AND a.source=s.source
        AND s.approved AND NOT s.paused AND s.paired";

async fn current(db: &PgPool, id: Uuid) -> Result<Check> {
    sqlx::query_as(CURRENT)
        .bind(id)
        .fetch_optional(db)
        .await?
        .context(STALE)
}

pub(crate) async fn authorized(db: &PgPool, id: Uuid) -> Result<Head> {
    let check = current(db, id).await?;
    let head = acceptance::head(check.path()?, check.base()?).await;
    if let Some(reason) = mismatch(head.as_ref(), &check.source) {
        bail!(reason)
    }
    let head = head.context(CHANGED)?;
    ensure!(
        head.commit == check.commit_id,
        "The registered checkout moved to another commit."
    );
    current(db, id).await?;
    Ok(head)
}

async fn watch_check(db: &PgPool, check: &Check) -> Result<()> {
    loop {
        tokio::time::sleep(Duration::from_millis(450)).await;
        current(db, check.id).await?;
        ensure!(
            acceptance::still_head(check.path()?, &check.commit_id).await,
            "The registered checkout moved or became unavailable."
        );
    }
}

// The single integration worker can run other checks while the host
// repairs a guest. When the repair finishes, execute the usual authorization
// and HEAD checks, even if the repair failed or the tag was withdrawn.
pub(crate) async fn next(app: &App, mut shutdown: watch::Receiver<bool>) -> Result<Duration> {
    let check = sqlx::query_as::<_, Check>(
        "UPDATE acceptance_checks SET status='running',detail='Confirming the integrated commit…'
        WHERE id=(SELECT a.id FROM acceptance_checks a WHERE a.status='queued'
            AND NOT EXISTS(
                SELECT FROM box_aliases x JOIN test_boxes b ON b.machine_id=x.box_id
                JOIN box_pool p ON p.machine_id=b.machine_id
                WHERE x.machine_id=a.machine_id AND b.live AND b.state='needs_look'
                  AND NOT (b.platform='windows' AND b.reset='rolling')
                  AND NOT p.paused AND box_in_hand(b.look,p.paused))
            ORDER BY a.created_at,a.id LIMIT 1 FOR UPDATE SKIP LOCKED)
        AND status='queued' RETURNING *",
    )
    .fetch_optional(&app.db)
    .await?;
    let Some(check) = check else {
        // One that waits for its box to be looked after.
        let waits: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM acceptance_checks WHERE status='queued')",
        )
        .fetch_one(&app.db)
        .await?;
        return Ok(if waits { LOOK } else { REST });
    };
    app.private_changed(&check.login);
    let interrupted = async {
        if !*shutdown.borrow() {
            let _ = shutdown.changed().await;
        }
    };
    let measured = crate::benchmarks::Bench::default();
    let result = tokio::select! {
        biased;
        // The row stays as it is: `recover` queues it again.
        _=interrupted=>return Ok(AGAIN),
        result=watch_check(&app.db,&check)=>result,
        result=check.perform(app, &measured)=>result,
    };
    // A check that failed or was cancelled measured what it measured.
    crate::benchmarks::store(&app.db, &measured, check.run_id, "DEV").await;
    if let Err(e) = result {
        // Only our own operator-facing messages cross this boundary.
        let detail = if e.is::<sqlx::Error>() {
            "Could not save the dev evidence.".to_string()
        } else {
            e.to_string()
        };
        sqlx::query(
            "UPDATE acceptance_checks SET finished_at=clock_timestamp(),
            detail=CASE WHEN cancel_requested THEN 'Cancelled.' ELSE $2 END,
            status=CASE WHEN cancel_requested THEN 'cancelled' ELSE 'blocked' END
            WHERE id=$1 AND status='running'",
        )
        .bind(check.id)
        .bind(
            detail
                .replace('\0', "")
                .chars()
                .take(2048)
                .collect::<String>(),
        )
        .execute(&app.db)
        .await?;
    }
    super::queue_changed(app, &check.login, None).await?;
    Ok(AGAIN)
}

#[cfg(test)]
#[tokio::test]
async fn acceptance_admits_marked_rolling_windows() -> Result<()> {
    let Some(cluster) = crate::test_db::Cluster::start() else {
        eprintln!("Acceptance queue test skipped: PostgreSQL server tools are not installed");
        return Ok(());
    };
    let app = crate::test_db::app(cluster.pool("postgres").await);
    sqlx::migrate!().run(&app.db).await?;
    sqlx::raw_sql(
        "INSERT INTO operators(login) VALUES('local') ON CONFLICT DO NOTHING;
         INSERT INTO dev_machines(name,kind,address,platform) VALUES
            ('example-linux','tailscale','linux.example','linux'),
            ('example-windows','tailscale','windows.example','windows');
         INSERT INTO machine_maintenance(machine_id) SELECT id FROM dev_machines ON CONFLICT DO NOTHING;
         INSERT INTO test_boxes(machine_id,platform,reset,peer_id,live,online,state,look)
            SELECT id,platform,'rolling',name,true,true,'needs_look',jsonb_build_object('reason','access')
            FROM dev_machines WHERE name LIKE 'example-%';
         INSERT INTO box_aliases SELECT machine_id,machine_id FROM test_boxes;
         INSERT INTO projects(path,name,mode,dev,verify)
            VALUES('/nonexistent','example','small','Local','');
         INSERT INTO project_environments(project_id,machine_id)
            SELECT id,machine_id FROM projects WHERE name='example';
         WITH p AS (
            SELECT id FROM projects WHERE name='example'
         ), c AS (
            INSERT INTO conversations(project_id,owner_login,title,role)
            SELECT id,'local','example','DEV' FROM p RETURNING id,project_id
         ), r AS (
            INSERT INTO runs(conversation_id,kind,prompt,dev,verify,machine_id,status,finished_at)
            SELECT c.id,'ask','example','Local','',b.machine_id,'complete',now() FROM c CROSS JOIN test_boxes b
            RETURNING id,machine_id
         )
         INSERT INTO acceptance_checks(run_id,project_id,login,machine_id,request_id,revision,source,commit_id,created_at)
         SELECT r.id,p.id,'local',r.machine_id,gen_random_uuid(),'example','{}','example',
            CASE WHEN b.platform='linux' THEN now()-interval '1 minute' ELSE now() END
         FROM r CROSS JOIN p JOIN test_boxes b ON b.machine_id=r.machine_id",
    )
    .execute(&app.db)
    .await?;
    // Stop after claiming a row, before any work on a checkout or machine.
    let (_shutdown, stop) = watch::channel(true);
    assert_eq!(next(&app, stop).await?, AGAIN);
    let statuses: Vec<(String, String)> = sqlx::query_as(
        "SELECT b.platform,a.status FROM acceptance_checks a
         JOIN test_boxes b USING(machine_id) ORDER BY b.platform",
    )
    .fetch_all(&app.db)
    .await?;
    assert_eq!(
        statuses,
        [("linux".into(), "queued".into()), ("windows".into(), "running".into())],
    );
    Ok(())
}

impl Check {
    fn path(&self) -> Result<&str> {
        self.source["path"].as_str().context(STALE)
    }
    fn base(&self) -> Result<&str> {
        self.source["base"].as_str().context(STALE)
    }
    fn tree(&self) -> Result<&str> {
        self.source["tree"].as_str().context(STALE)
    }

    async fn stage(&self, app: &App, detail: &str) -> Result<()> {
        sqlx::query(
            "UPDATE acceptance_checks SET detail=$2
            WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
        )
        .bind(self.id)
        .bind(detail)
        .fetch_one(&app.db)
        .await?;
        app.private_changed(&self.login);
        Ok(())
    }

    async fn merged(
        &self,
        app: &App,
        head: &Head,
        previous: Option<&str>,
    ) -> Result<Option<String>> {
        let Some(number) = self.number else {
            return Ok(None);
        };
        self.stage(app, "Reading the merged PR and selected CI on GitHub…")
            .await?;
        let gh = &self.source["github"];
        let expected = previous.or_else(|| {
            if gh["number"] == number {
                gh["head"].as_str()
            } else {
                None
            }
        });
        let receipt = github::check(
            &app.db,
            github::Request {
                project: self.project_id,
                revision: gh["revision"].as_i64().context(STALE)?,
                number,
                base: self.base()?,
                tree: self.tree()?,
                commit: &self.commit_id,
                parents: &head.parents,
                head: expected,
                bot_pr: self
                    .source
                    .get("bot_pr")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()
                    .context(STALE)?,
            },
        )
        .await;
        current(&app.db, self.id).await?;
        sqlx::query("UPDATE acceptance_checks SET merge=$2 || jsonb_build_object('checked_at',clock_timestamp())
            WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id")
            .bind(self.id).bind(&receipt).fetch_one(&app.db).await?;
        if receipt["ready"] != true {
            bail!(
                "{}",
                receipt["result"]
                    .as_str()
                    .unwrap_or("Could not confirm the merged PR.")
            )
        }
        Ok(Some(
            receipt["head"]
                .as_str()
                .context("Missing PR head.")?
                .to_owned(),
        ))
    }

    async fn perform(&self, app: &App, measured: &crate::benchmarks::Bench) -> Result<()> {
        let bot_pr = self.source.get("bot_pr").is_some();
        ensure!(!bot_pr || self.machine_id == environments::HERE, STALE);
        let head = authorized(&app.db, self.id).await?;
        let pr_head = self.merged(app, &head, None).await?;
        // A saved drive follows a passing check on this exact commit.
        if let Some(drive) = &self.drive {
            if !drive.passed {
                return self.failed(app, "Live drive failed.").await;
            }
            return self.finish(app, pr_head).await;
        }
        self.stage(app, "Preparing a private copy of the integrated tree…")
            .await?;
        let target = &self.source["target"];
        let verify = target["verify"].as_str().context(STALE)?;
        let live = target["live_drive"].as_str().context(STALE)?;
        let packs: Vec<String> = serde_json::from_value(target["packs"].clone()).context(STALE)?;
        ensure!(
            !verify.trim().is_empty() && verify.len() <= 8192 && live.len() <= 8192,
            STALE
        );
        ensure!(
            crate::runner::dev::validate_packs(&packs, target["platform"].as_str().context(STALE)?)
                .is_ok(),
            STALE
        );
        ensure!(
            crate::runner::dev::current(&packs, &target["pack_versions"]),
            STALE
        );
        let remote = if self.machine_id == environments::HERE {
            None
        } else {
            let machine = sqlx::query_as::<_, Machine>(
                "SELECT * FROM dev_machines WHERE id=$1 AND revision=$2",
            )
            .bind(self.machine_id)
            .bind(target["machine_revision"].as_i64().context(STALE)?)
            .fetch_one(&app.db)
            .await?;
            Some(Remote {
                app: app.clone(),
                machine,
                project: self.project_id,
                run: self.id,
                acceptance: true,
                revit_year: target["revit_year"].as_str().unwrap_or_default().into(),
            })
        };
        let mut snapshot=Snapshot::stage(self.path()?,self.base()?,self.tree()?,packs,remote,bot_pr).await
            .context("Could not stage the exact tree. Check local Git objects and the 64 MiB snapshot limit.")?;
        snapshot.measured = measured.clone();
        snapshot.tests = Some(crate::test_files::Project::of(app, self.project_id));
        authorized(&app.db, self.id).await?;
        self.stage(app, "Running the saved dev check…").await?;
        let unavailable = if self.machine_id == environments::HERE {
            "Could not verify an unchanged copy. Check the saved command and local add-ons."
        } else {
            "Could not verify on the selected dev machine. Check runner availability, pairing and add-ons."
        };
        let (passed, log, receipts) = if let Some(named) = target.get("named_checks") {
            // Each invocation prepares a fresh copy from the same Git objects.
            // Recheck the grant and HEAD at every boundary, even on failure.
            let snapshot = &snapshot;
            let evidence = checks::run(
                verify,
                named,
                self.tree()?,
                |script, _, limit| async move {
                    authorized(&app.db, self.id).await?;
                    let result = snapshot.verify_named(app, self.id, &script, limit).await;
                    authorized(&app.db, self.id).await?;
                    result.context(unavailable)
                },
                |_| false,
            )
            .await
            .context(STALE)?;
            authorized(&app.db, self.id).await?;
            (
                (!evidence.blocked).then_some(evidence.passed),
                evidence.log,
                json!(evidence.checks),
            )
        } else {
            let (passed, log) = snapshot
                .verify(app, self.id, verify)
                .await
                .context(unavailable)?;
            (Some(passed), log, json!([]))
        };
        sqlx::query("UPDATE acceptance_checks SET passed=$2,log=$3,checks=$4 WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id")
            .bind(self.id).bind(passed).bind(log.replace('\0',"�").chars().take(100000).collect::<String>())
            .bind(receipts).fetch_one(&app.db).await?;
        let passed = passed.context(unavailable)?;
        if !passed {
            return self.failed(app, "The saved dev check failed.").await;
        }
        if !live.is_empty() {
            authorized(&app.db, self.id).await?;
            self.stage(app, "Running the saved Live drive scenario…")
                .await?;
            let drive=snapshot.drive(app,self.run_id,self.id,live).await.context("Live drive could not verify the unchanged tree. Check the scenario, runner and evidence.")?;
            if !drive.passed {
                return self.failed(app, "Live drive failed.").await;
            }
        }
        drop(snapshot);
        self.finish(app, pr_head).await
    }

    async fn finish(&self, app: &App, pr_head: Option<String>) -> Result<()> {
        self.stage(app, "Confirming the commit and dev evidence…")
            .await?;
        if pr_head.is_some() {
            let head = authorized(&app.db, self.id).await?;
            self.merged(app, &head, pr_head.as_deref()).await?;
        }
        authorized(&app.db, self.id).await?;
        let mut tx = app.db.begin().await?;
        lock(&mut tx, self.run_id, &self.login).await?;
        sqlx::query(CURRENT)
            .bind(self.id)
            .fetch_optional(&mut *tx)
            .await?
            .context(STALE)?;
        sqlx::query("UPDATE acceptance_checks SET status='passed',finished_at=clock_timestamp(),detail='Saved dev checks passed.'
            WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id")
            .bind(self.id).fetch_one(&mut *tx).await?;
        sqlx::query(
            "UPDATE acceptance_checks SET seal=acceptance_seal(acceptance_checks) WHERE id=$1",
        )
        .bind(self.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("SELECT id FROM acceptance_current WHERE id=$1")
            .bind(self.id)
            .fetch_optional(&mut *tx)
            .await?
            .context("The saved dev evidence changed. Run a fresh check.")?;
        ensure!(
            acceptance::still_head(self.path()?, &self.commit_id).await,
            "The registered checkout moved before publication."
        );
        tx.commit().await?;
        Ok(())
    }

    async fn failed(&self, app: &App, reason: &str) -> Result<()> {
        sqlx::query(
            "UPDATE acceptance_checks SET status='failed',finished_at=clock_timestamp(),detail=$2
            WHERE id=$1 AND status='running' AND NOT cancel_requested RETURNING id",
        )
        .bind(self.id)
        .bind(reason)
        .fetch_one(&app.db)
        .await?;
        Ok(())
    }
}
