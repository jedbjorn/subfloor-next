//! Test a proposed dev environment on a disposable copy of committed HEAD.
//! The caller owns registration and the final settings transaction. This
//! proof never updates a delivery, acceptance check or project configuration.
use super::{
    acceptance::{self, Snapshot},
    checks,
    dev::{self, Machine, Pack, Remote, Target, Verification},
    drive,
};
use crate::{
    App,
    environments::{HERE, setup},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use sqlx::{Postgres, Transaction};
use std::{collections::VecDeque, path::Path, time::Duration};
use tokio::{
    sync::watch,
    time::{sleep, timeout},
};
use uuid::Uuid;

const CHANGED: &str = "Project access, settings or dev box changed. Refresh and retry setup.";
const HEAD: &str =
    "Check that the project has a local committed HEAD and that Git and Bubblewrap are available.";
const MOVED: &str = "Committed HEAD changed. Run setup again on the current commit.";
const BUSY: &str = "Wait for work or maintenance on this dev box to finish.";
const STOPPED: &str = "Setup stopped. Check the current environment before retrying.";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Head {
    pub commit: String,
    pub tree: String,
}

pub(crate) async fn head(path: &str) -> Result<Head> {
    let commit = timeout(Duration::from_secs(2), acceptance::resolve(Path::new(path)))
        .await
        .ok()
        .and_then(Result::ok)
        .context(HEAD)?;
    let checked = acceptance::head(path, &commit).await.context(HEAD)?;
    ensure!(checked.commit == commit, MOVED);
    Ok(Head {
        commit,
        tree: checked.tree,
    })
}

pub(crate) async fn still_head(path: &str, expected: &Head) -> bool {
    acceptance::still_head(path, &expected.commit).await
}

pub(crate) struct Proposal {
    pub run: Uuid,
    pub login: String,
    pub grant: Uuid,
    pub project: Uuid,
    pub path: String,
    pub head: Head,
    pub environment_revision: i64,
    pub active: Uuid,
    pub machine: Uuid,
    pub machine_revision: i64,
    pub pause_revision: i64,
    pub assignment_id: Uuid,
    pub settings_revision: i64,
    pub target: Option<Target>,
    pub probe: Value,
    pub packs: Vec<String>,
    pub pack_versions: Value,
    pub revit_year: String,
    pub verify: String,
    pub named_checks: Value,
    pub live_drive: String,
    pub run_live: bool,
}

pub(crate) struct Receipt {
    pub passed: bool,
    pub summary: String,
    pub environment_revision: i64,
}

impl Proposal {
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.verify.trim().is_empty()
                && self.verify.len() <= 8192
                && !self.verify.contains('\0'),
            "Supply the project's saved check."
        );
        ensure!(
            checks::normalize(&self.verify, &self.named_checks).map_err(anyhow::Error::msg)?
                == self.named_checks,
            "Check the names and scripts for additional checks."
        );
        ensure!(
            self.live_drive.len() <= 8192
                && !self.live_drive.contains('\0')
                && (!self.run_live || !self.live_drive.trim().is_empty()),
            "Supply a Live drive scenario before running it."
        );
        ensure!(
            self.probe["available"] == true && self.probe["runner"] == true,
            "Check that the dev box and its runner are available."
        );
        ensure!(
            self.machine == HERE
                || (self.probe["named_checks"] == true && self.probe["runner_version"].is_string()),
            "Update the paired runner to verify individual checks."
        );
        ensure!(
            !self.run_live || self.probe["live_drive"] == true,
            "Enable Live drive on the selected dev runner."
        );
        ensure!(
            self.packs.windows(2).all(|pair| pair[0] < pair[1])
                && self.pack_versions == dev::versions(&self.packs)
                && (self.revit_year.is_empty()
                    || (dev::valid_year(&self.revit_year)
                        && self.packs.iter().any(|id| id == "revit"))),
            "Review the selected add-on versions and Revit year."
        );
        Ok(())
    }

    fn year(&self, pack: &Pack) -> &str {
        if pack.id == "revit" {
            &self.revit_year
        } else {
            ""
        }
    }
}

pub(super) struct Lease<'a> {
    app: &'a App,
    proposal: &'a Proposal,
    token: Uuid,
    environment_revision: i64,
    shutdown: watch::Receiver<bool>,
}

impl Lease<'_> {
    pub(super) fn work(&self) -> crate::environments::boxes::exclusion::Work {
        crate::environments::boxes::exclusion::Work::Setup {
            run: Some(self.proposal.run),
            token: self.token,
        }
    }

    // All effects use this exact grant, assignment and connection. The
    // selected machine can differ from the one under test until activation.
    async fn lock(&self, tx: &mut Transaction<'_, Postgres>, reserve: bool) -> Result<Machine> {
        let p = self.proposal;
        sqlx::query("SET LOCAL lock_timeout='2s'")
            .execute(&mut **tx)
            .await
            .context(BUSY)?;
        let mut machine = sqlx::query_as::<_, Machine>(
            "SELECT d.* FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             JOIN projects p ON p.id=m.project_id
             JOIN dev_environments e ON e.project_id=p.id
             JOIN dev_machines d ON d.id=e.machine_id
             JOIN machine_maintenance s ON s.machine_id=d.id
             WHERE r.id=$1 AND c.role='ADM' AND c.owner_login=$2 AND r.kind='ask'
             AND r.setup_taken AND r.setup_grant=$3 AND m.grant_id=$3 AND m.role='admin'
             AND r.status='running' AND NOT r.cancel_requested AND NOT r.interrupted
             AND r.job_parent IS NULL AND NOT r.job_follow_up
             AND p.id=$4 AND p.path=$5
             AND p.environment_revision=$6 AND p.machine_id=$7 AND d.id=$8
             AND d.revision=$9 AND NOT s.paused AND s.pause_revision=$10
             AND e.assignment_id=$11 AND e.revision=$12 AND d.observation=$13
             AND ($14 OR (s.setup_id=$15 AND s.setup_project=p.id AND s.setup_until>clock_timestamp()))
             FOR SHARE OF r,c,m,p,e,d FOR UPDATE OF s"
        ).bind(p.run).bind(&p.login).bind(p.grant).bind(p.project).bind(&p.path)
            .bind(self.environment_revision).bind(p.active).bind(p.machine)
            .bind(p.machine_revision).bind(p.pause_revision).bind(p.assignment_id)
            .bind(p.settings_revision).bind(&p.probe).bind(reserve).bind(self.token)
            .fetch_optional(&mut **tx).await.context(BUSY)?.context(CHANGED)?;
        if let Some(target) = &p.target {
            target.bind(&mut machine)?;
            target.current(&self.app.cfg.state)?;
        }
        // An existing private connection still has to match its pinned
        // target. A shared guest can instead prove its live Tailscale
        // identity under the same setup grant and runner reservation.
        let authorized = match (p.machine == HERE, &p.target) {
            (true, None) => machine.kind == "local" && machine.bound(),
            (false, Some(_)) => machine.kind != "local" && machine.bound(),
            (false, None) if machine.kind == "tailscale" => {
                machine.reserved_tagged() || machine.tagged(&mut **tx, &self.app.cfg.state).await
            }
            _ => false,
        };
        ensure!(authorized, CHANGED);
        ensure!(still_head(&p.path, &p.head).await, MOVED);
        ensure!(!*self.shutdown.borrow(), STOPPED);
        Ok(machine)
    }

    async fn reserve(&self) -> Result<Machine> {
        let p = self.proposal;
        let mut tx = self.app.db.begin().await.context(BUSY)?;
        let machine = self.lock(&mut tx, true).await?;
        dev::validate_packs(&p.packs, &machine.platform).map_err(|e| anyhow::Error::msg(e.1))?;
        if p.machine == HERE {
            sqlx::query("SELECT pg_advisory_xact_lock(1820103371)")
                .execute(&mut *tx)
                .await
                .context(BUSY)?;
        }
        if crate::acceptance::busy(&mut tx, p.machine).await.context(BUSY)? {
            return Err(dev::MachineBusy(BUSY).into());
        }
        let held = sqlx::query("UPDATE machine_maintenance SET setup_until=clock_timestamp()+interval '60 seconds',
            setup_project=$2,setup_id=$3 WHERE machine_id=$1 AND setup_until<=clock_timestamp()")
            .bind(p.machine).bind(p.project).bind(self.token).execute(&mut *tx).await.context(BUSY)?;
        if held.rows_affected() == 0 {
            return Err(dev::MachineBusy(BUSY).into());
        }
        tx.commit().await.context(BUSY)?;
        Ok(machine)
    }

    pub(super) async fn authorized(&self) -> Result<()> {
        let mut tx = self.app.db.begin().await.context(CHANGED)?;
        self.lock(&mut tx, false).await?;
        tx.commit().await.context(CHANGED)
    }

    pub(super) fn matches(
        &self,
        remote: &Remote,
        tree: &str,
        packs: &[String],
        probe: &Value,
    ) -> bool {
        let p = self.proposal;
        remote.run == p.run
            && remote.project == p.project
            && remote.machine.id == p.machine
            && remote.machine.revision == p.machine_revision
            && remote.revit_year == p.revit_year
            && tree == p.head.tree
            && packs == p.packs
            && probe == &p.probe
    }

    // Poll throughout long-running checks. Dropping the operation closes the
    // process group. A lost host leaves at most a minute on the setup lease.
    async fn monitor(&self) -> Result<()> {
        loop {
            for _ in 0..15 {
                sleep(Duration::from_secs(1)).await;
                self.authorized().await?;
            }
            sqlx::query(
                "UPDATE machine_maintenance SET setup_until=clock_timestamp()+interval '60 seconds'
                WHERE machine_id=$1 AND setup_id=$2 AND NOT paused AND setup_until>clock_timestamp()
                RETURNING machine_id",
            )
            .bind(self.proposal.machine)
            .bind(self.token)
            .fetch_one(&self.app.db)
            .await
            .context(CHANGED)?;
        }
    }

    async fn command(&self, snapshot: &Snapshot, script: &str) -> Result<checks::Execution> {
        let p = self.proposal;
        self.authorized().await?;
        let result = if let Some(remote) = &snapshot.remote {
            remote
                .verify(
                    &snapshot.checkout,
                    &p.head.tree,
                    script,
                    &p.packs,
                    Verification::Baseline(self),
                    &super::Keep::loose(true),
                )
                .await
        } else {
            let keep = super::Keep {
                tests: snapshot.tests.as_ref(),
                ..super::Keep::loose(true)
            };
            super::verify_copy(
                &snapshot.checkout,
                &p.head.tree,
                script,
                &p.packs,
                keep,
                || self.authorized(),
            )
            .await
        };
        self.authorized().await?;
        result
    }

    async fn guarded<T>(&self, future: impl Future<Output = Result<T>>) -> Result<T> {
        let mut stop = self.shutdown.clone();
        tokio::select! {
            biased;
            _ = stop.changed() => bail!(STOPPED),
            stopped = self.monitor() => {stopped?; bail!(STOPPED)},
            result = future => result,
        }
    }

    async fn packs(&mut self, machine: &Machine, steps: &mut Steps) -> Result<bool> {
        let p = self.proposal;
        for id in &p.packs {
            let pack = dev::catalog()
                .iter()
                .find(|pack| pack.id == id)
                .context(CHANGED)?;
            let year = p.year(pack);
            // These services on a Mac have a disposable per-command setup
            // but no isolated built-in exercise. Never record a pack pass.
            if machine.platform == "macos"
                && matches!(pack.id, "postgres" | "pm2")
                && setup::prerequisites(pack, &p.probe, year).is_none()
            {
                steps.record("tools found. No separate setup test on macOS.");
                continue;
            }
            let (test, output) = self
                .guarded(setup::exercise(
                    self.app,
                    machine,
                    pack,
                    year,
                    &p.probe,
                    self.work(),
                    || self.authorized(),
                ))
                .await?;
            let mut tx = self.app.db.begin().await.context(CHANGED)?;
            self.lock(&mut tx, false).await?;
            setup::save_test(&mut tx, machine, pack, year, &test)
                .await
                .context(CHANGED)?;
            // A changed shared capability can stale previous work on this
            // active environment. Carry forward only our own invalidation.
            let revision =
                sqlx::query_scalar("SELECT environment_revision FROM projects WHERE id=$1")
                    .bind(p.project)
                    .fetch_one(&mut *tx)
                    .await
                    .context(CHANGED)?;
            tx.commit().await.context(CHANGED)?;
            self.environment_revision = revision;
            if test["status"] != "passed" {
                let status = if test["status"] == "failed" {
                    "failed"
                } else {
                    "blocked"
                };
                steps.record(&format!(
                    "setup {status}. {}",
                    test["detail"].as_str().unwrap_or(pack.setup)
                ));
                steps.output(&output);
                return Ok(false);
            }
            steps.record(&format!(
                "setup passed ({})",
                test["observed"].as_str().context(CHANGED)?
            ));
        }
        Ok(true)
    }

    async fn verify(
        &self,
        machine: Machine,
        plan: &[checks::Check],
        steps: &mut Steps,
    ) -> Result<bool> {
        let p = self.proposal;
        let remote = (p.machine != HERE).then(|| Remote {
            app: self.app.clone(),
            machine,
            project: p.project,
            run: p.run,
            acceptance: false,
            step: None,
            revit_year: p.revit_year.clone(),
        });
        steps.phase = Some("Snapshot");
        let Ok(mut snapshot) = Snapshot::stage(
            &p.path,
            &p.head.commit,
            &p.head.tree,
            p.packs.clone(),
            remote,
            false,
        )
        .await
        else {
            steps.record("blocked. Check the project's Git objects and the 64 MiB snapshot limit.");
            return Ok(false);
        };
        snapshot.tests = Some(crate::test_files::Project::of(self.app, p.project));
        steps.phase = None;
        let mut passed_all = true;
        for check in plan {
            let result = self.command(&snapshot, &check.script).await;
            let output = result.as_ref().map_or_else(
                |error| checks::Stop::output(error).to_owned(),
                |execution| execution.log.end(checks::SETUP_LOG),
            );
            let note = result.as_ref().map(|execution| execution.note.clone()).unwrap_or_default();
            let result = result.map(|execution| execution.code);
            if !steps.outcome(result) {
                steps.output(&output);
                passed_all = false;
            } else if !note.is_empty() {
                steps.details.push(note);
            }
        }
        if p.run_live {
            let observed = drive::observe(
                &snapshot.checkout,
                &p.head.tree,
                &p.live_drive,
                &p.packs,
                1,
                snapshot.remote.as_ref(),
                Some(drive::Guard::Baseline(self)),
                None,
                snapshot.tests.as_ref(),
            )
            .await;
            self.authorized().await?;
            let output = observed
                .as_ref()
                .map_or_else(checks::Stop::output, |observation| observation.log.as_str());
            let output = checks::setup_tail(output);
            let note = observed.as_ref().map(|observation| observation.note.clone()).unwrap_or_default();
            let result = observed.and_then(drive::baseline);
            let silent = matches!(result, Ok((_, true)));
            let passed = steps.outcome(result.map(|(code, _)| Some(code.into())));
            if !passed {
                steps.output(&output);
            }
            if passed && !note.is_empty() {
                steps.details.push(note);
            }
            if silent {
                steps
                    .details
                    .push("Live drive: no transcript or media.".into());
            }
            passed_all &= passed;
        }
        Ok(passed_all)
    }

    async fn perform(
        &mut self,
        machine: Machine,
        plan: &[checks::Check],
        steps: &mut Steps,
    ) -> Result<bool> {
        let p = self.proposal;
        self.authorized().await?;
        let packs = if p.packs.is_empty() {
            true
        } else {
            let ready = self.guarded(machine.ready(
                self.app, self.work(),
                None, Some(p.project), true, true, || self.authorized(),
            )).await?;
            let tested = self.packs(&machine, steps).await?;
            self.guarded(ready.finish(self.app)).await?;
            tested
        };
        let passed = packs && self.guarded(self.verify(machine, plan, steps)).await?;
        steps.phase = Some("Final setup check");
        self.authorized().await?;
        ensure!(head(&p.path).await? == p.head, MOVED);
        Ok(passed)
    }
}

// Completed steps stay when a later one ends the test. The remaining labels
// are skipped.
struct Steps {
    pending: VecDeque<String>,
    details: Vec<String>,
    phase: Option<&'static str>,
}

impl Steps {
    fn new(p: &Proposal, plan: &[checks::Check]) -> Self {
        let mut pending = VecDeque::new();
        for id in &p.packs {
            pending.push_back(format!("{id} v{}", p.pack_versions[id]));
        }
        pending.extend(plan.iter().map(|check| check.label.clone()));
        if p.run_live {
            pending.push_back("Live drive".into());
        }
        Self {
            pending,
            details: vec![format!(
                "Committed HEAD {} · tree {}",
                p.head.commit, p.head.tree
            )],
            phase: None,
        }
    }

    fn record(&mut self, result: &str) {
        let label = self
            .phase
            .take()
            .map(String::from)
            .or_else(|| self.pending.pop_front())
            .unwrap_or_else(|| "Setup".into());
        self.details.push(format!("{label} {result}"));
    }

    fn output(&mut self, output: &str) {
        let output = checks::setup_tail(output);
        if !output.is_empty() {
            self.details
                .push(format!("End of check output (data only)\n{output}"));
        }
    }

    fn outcome(&mut self, result: Result<Option<i64>>) -> bool {
        match result {
            Ok(Some(0)) => {
                self.record("passed");
                return true;
            }
            Ok(Some(code)) if code > 0 => self.record(&format!(
                "failed · exit {code}. Review the test. For a code fix, use DEV, integrate, then retry."
            )),
            Ok(Some(code)) => self.record(&format!("blocked · runner returned {code}. Check the runner.")),
            Ok(None) => self.record("blocked · no exit code. Check the runner."),
            Err(e) => match checks::Stop::reason(&e) {
                Some(checks::Stop::ChangedFiles) => self.record(&format!(
                    "blocked · {e} Write generated output to ignored paths or a temporary directory."
                )),
                Some(checks::Stop::Unavailable(code)) => self.record(&format!(
                    "blocked · exit {code}. Check the command name and executable tools on the target."
                )),
                reason @ (Some(checks::Stop::NotStarted) | None) => {
                    self.record(if reason.is_some() {
                        "blocked · check did not start."
                    } else {
                        "blocked · check returned no valid result."
                    });
                    self.output(&crate::vault::detect::box_output(&format!("{e:#}")));
                }
            }
        }
        false
    }

    fn summary(mut self) -> String {
        self.details.extend(
            self.pending
                .into_iter()
                .map(|label| format!("{label} skipped")),
        );
        self.details.join("\n")
    }
}

pub(crate) async fn run(
    app: &App,
    proposal: &Proposal,
    shutdown: watch::Receiver<bool>,
) -> Result<Receipt> {
    proposal.validate()?;
    ensure!(!*shutdown.borrow(), STOPPED);
    ensure!(head(&proposal.path).await? == proposal.head, MOVED);
    let mut lease = Lease {
        app,
        proposal,
        token: Uuid::new_v4(),
        shutdown,
        environment_revision: proposal.environment_revision,
    };
    let plan = checks::plan(&proposal.verify, &proposal.named_checks)?;
    let mut steps = Steps::new(proposal, &plan);
    use crate::environments::boxes::exclusion;
    let mut stop = lease.shutdown.clone();
    let machine = tokio::select! {
        biased;
        _ = stop.changed() => bail!(STOPPED),
        machine = exclusion::brief(|| lease.reserve()) => machine?,
    };
    app.changed();
    // No clock: a project's checks can take hours. Cancelling the turn, a
    // change of access and the end of the server all stop it (`guarded`).
    let result = lease.perform(machine, &plan, &mut steps).await;
    sqlx::query(
        "UPDATE machine_maintenance SET setup_until='-infinity',setup_id=NULL,setup_project=NULL
        WHERE machine_id=$1 AND setup_id=$2",
    )
    .bind(proposal.machine)
    .bind(lease.token)
    .execute(&app.db)
    .await
    .context(CHANGED)?;
    app.changed();
    let passed = result?;
    Ok(Receipt {
        passed,
        summary: steps.summary(),
        environment_revision: lease.environment_revision,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{git, process};
    use serde_json::json;

    #[test]
    fn setup_reports_the_cause_when_the_runner_returns_no_result() {
        let mut steps = Steps {
            pending: ["Verification".into()].into(),
            details: Vec::new(),
            phase: None,
        };
        assert!(!steps.outcome(Err(anyhow::anyhow!(
            "Missing example runner receipt"
        ))));
        let summary = steps.summary();
        assert!(summary.contains("Verification blocked"));
        assert!(summary.contains("Missing example runner receipt"));
    }

    #[tokio::test]
    async fn moving_to_another_commit_with_the_same_tree_stales_proof() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().to_str().unwrap();
        git::initialize(root.path()).await?;
        let first = head(path).await?;
        tokio::fs::write(root.path().join("untracked"), "private").await?;
        assert_eq!(first, head(path).await?);
        let mut git = process::command(Path::new("/usr/bin/git"), root.path());
        git.env("GIT_CONFIG_NOSYSTEM", "1").args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "Same tree",
        ]);
        process::output(&mut git, 1024).await?;
        let second = head(path).await?;
        assert_eq!(first.tree, second.tree);
        assert_ne!(first.commit, second.commit);
        assert!(!still_head(path, &first).await);
        assert!(still_head(path, &second).await);
        Ok(())
    }

    #[test]
    fn live_setup_requires_bounded_observations_and_a_successful_exit() {
        let observed = |code: i32, log: &str, files: Value| {
            drive::baseline(
                serde_json::from_value(json!({
                    "code":code,"log":log,"files":files,"omitted":false
                }))
                .unwrap(),
            )
        };
        assert_eq!(
            observed(0, "observed response", json!([])).unwrap(),
            (0, false)
        );
        assert_eq!(
            observed(1, "assertion failed", json!([])).unwrap(),
            (1, false)
        );
        assert!(observed(127, "missing tool", json!([])).is_err());
        assert_eq!(observed(0, "", json!([])).unwrap(), (0, true));
        assert_eq!(observed(1, "", json!([])).unwrap(), (1, true));
        assert_eq!(
            observed(0, "", json!([["unrelated.html", "YQ=="]])).unwrap(),
            (0, true)
        );
        assert!(observed(0, &"x".repeat(100_001), json!([])).is_err());
    }
}
