//! A test box for a release's own tests. It waits in the same queue as every
//! agent, and the host hands the box back with the same check.
use super::{Caller, lease, rules};
use crate::{
    App,
    runner::boxes::{self as transport, Outcome, Target},
};
use anyhow::Context;
use std::{path::Path, time::Duration};
use uuid::Uuid;

/// Whether the release behind a lease or a queue place still works, for
/// `x.release_id`.
pub(super) const ALIVE: &str = "EXISTS(SELECT FROM releases v WHERE v.id=x.release_id
    AND v.status='running' AND NOT v.cancel_requested)";

/// Keeps the lease alive until it is dropped.
struct Beat(tokio::task::JoinHandle<()>);
impl Drop for Beat {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn beat(app: &App, release: Uuid) -> Beat {
    let app = app.clone();
    Beat(tokio::spawn(async move {
        loop {
            let renewed = sqlx::query(
                "WITH lease AS (UPDATE box_leases SET heartbeat_until=now()+make_interval(secs=>$2)
                    WHERE release_id=$1 AND phase IN ('preparing','held'))
                 UPDATE box_queue SET seen_until=now()+make_interval(secs=>$2) WHERE release_id=$1",
            )
            .bind(release)
            .bind(rules::HEARTBEAT_SECONDS as f64)
            .execute(&app.db)
            .await;
            if let Err(e) = renewed {
                eprintln!("Could not renew a release's test box: {e}");
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    }))
}

pub(crate) struct TestBox {
    app: App,
    project: Uuid,
    machine: Uuid,
    pub name: String,
    target: Target,
    /// The folder of the project's test files on the box, once given.
    tests: std::sync::OnceLock<String>,
    _beat: Beat,
}

/// Wait for a test box of this project and hold it.
pub(crate) async fn take(
    app: &App,
    project: Uuid,
    login: &str,
    release: Uuid,
    why: &str,
) -> anyhow::Result<Result<TestBox, String>> {
    // One left from before a restart goes back first.
    let old =
        sqlx::query_scalar::<_, Uuid>("SELECT machine_id FROM box_leases WHERE release_id=$1")
            .bind(release)
            .fetch_optional(&app.db)
            .await?;
    if let Some(machine) = old {
        lease::end(app, machine, rules::Ending::RunEnded).await?;
        while sqlx::query_scalar("SELECT EXISTS(SELECT FROM box_leases WHERE release_id=$1)")
            .bind(release)
            .fetch_one(&app.db)
            .await?
        {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    let caller = Caller {
        app: app.clone(),
        run: release,
        conversation: release,
        project,
        login: login.to_owned(),
    };
    let (machine, name) = match caller.choose(None, None).await {
        Ok(found) => found,
        Err(e) => return Ok(Err(e.1)),
    };
    sqlx::query(
        "INSERT INTO box_queue(machine_id,lane,holder_kind,release_id,project_id,login,role,why,minutes,request_key,seen_until,image)
         SELECT $1,$2,'operator',$3,$4,$5,'DEV',$6,$7,$3,now()+make_interval(secs=>$8),
            CASE WHEN b.reset<>'snapshots' THEN NULL
                WHEN EXISTS(SELECT FROM box_images i WHERE i.machine_id=$1 AND i.kind='ready'
                    AND i.state='current' AND i.project_id=$4) THEN 'ready' ELSE 'fresh' END
         FROM test_boxes b WHERE b.machine_id=$1 ON CONFLICT DO NOTHING",
    )
    .bind(machine)
    .bind(rules::lane(login))
    .bind(release)
    .bind(project)
    .bind(login)
    .bind(why)
    .bind(rules::MAX_MINUTES as i32)
    .bind(rules::HEARTBEAT_SECONDS as f64)
    .execute(&app.db)
    .await?;
    let beat = beat(app, release);
    app.changed();
    lease::poke();
    loop {
        let row = sqlx::query_as::<_, (String, String, String)>(
            "SELECT l.phase,b.account,m.address FROM box_leases l JOIN test_boxes b USING (machine_id)
             JOIN dev_machines m ON m.id=l.machine_id WHERE l.release_id=$1",
        )
        .bind(release)
        .fetch_optional(&app.db)
        .await?;
        match row {
            Some((phase, account, address)) if phase == "held" => {
                return Ok(Ok(TestBox {
                    app: app.clone(),
                    project,
                    machine,
                    name,
                    target: Target { account, address },
                    tests: Default::default(),
                    _beat: beat,
                }));
            }
            Some(_) => {}
            None => {
                let waits: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT FROM box_queue WHERE release_id=$1)
                        OR EXISTS(SELECT FROM box_leases WHERE release_id=$1)",
                )
                .bind(release)
                .fetch_one(&app.db)
                .await?;
                if !waits {
                    // The host refused it: its reason is the last event's.
                    let why = sqlx::query_scalar::<_, Option<String>>(
                        "SELECT detail->>'message' FROM box_events WHERE machine_id=$1 AND request_key=$2
                         AND kind='refused' ORDER BY id DESC LIMIT 1",
                    )
                    .bind(machine)
                    .bind(release)
                    .fetch_optional(&app.db)
                    .await?
                    .flatten();
                    return Ok(Err(why.unwrap_or_else(|| lease::NO_ANSWER.into())));
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

impl TestBox {
    /// The commit as a Git checkout, and the built files beside it in
    /// `.subfloor-release`. False when the box did not take them.
    pub(crate) async fn put(
        &self,
        repo: &Path,
        commit: &str,
        files: &[std::path::PathBuf],
    ) -> anyhow::Result<bool> {
        let scratch = self.app.cfg.state.join("runner-scratch");
        let bundle = transport::pack(repo, commit, &scratch).await?;
        let put = transport::send(&self.target, &bundle, self.project).await?;
        if !matches!(put.outcome, Outcome::Exited(0)) {
            return Ok(false);
        }
        // The test steps read the project's test files; a box that cannot
        // get them stops the release and says why.
        let tests = crate::test_files::Project::of(&self.app, self.project);
        if let Some(given) =
            crate::test_files::to_box(self.machine, &self.target, &tests, repo, commit, None)
                .await?
        {
            let _ = self.tests.set(given.path);
        }
        let dir = transport::work_dir(self.project);
        for file in files {
            let name = file.file_name().context("file name")?.to_string_lossy();
            let size = tokio::fs::metadata(file).await?.len();
            let ran = transport::exec_file(
                &self.target,
                &format!(
                    "( cd {dir} && mkdir -p .subfloor-release && cat > .subfloor-release/{} )",
                    transport::quote(&name)
                ),
                file,
                size,
                4096,
                Duration::from_secs(600 + (size >> 20)),
            )
            .await?;
            if !matches!(ran.outcome, Outcome::Exited(0)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// One step in the checkout. Its output, and how it ended: None when the
    /// box did not say.
    pub(crate) async fn run(
        &self,
        script: &str,
        env: &[(&str, String)],
    ) -> anyhow::Result<(String, Option<i32>)> {
        let mut line = format!("cd {} && export", transport::work_dir(self.project));
        for (name, value) in env {
            line += &format!(" {name}={}", transport::quote(value));
        }
        line += " RELEASE_FILES=\"$PWD/.subfloor-release\"";
        if let Some(tests) = self.tests.get() {
            line += &format!(" {}=\"{tests}\"", crate::test_files::VARIABLE);
        }
        line += " && exec /bin/sh -eu -c ";
        line += &transport::quote(script);
        let ran = transport::run(
            &self.target,
            // Both streams in the order they were written.
            &format!("( {line} ) 2>&1"),
            4 << 20,
            Duration::from_secs(rules::MAX_MINUTES as u64 * 60),
        )
        .await?;
        let code = match ran.outcome {
            Outcome::Exited(code) => Some(code),
            _ => None,
        };
        let cut = if ran.truncated {
            "\n[output cut]\n"
        } else {
            ""
        };
        Ok((ran.stdout + cut, code))
    }

    /// Hand it back. The host's check goes on by itself.
    pub(crate) async fn release(self) {
        if let Err(e) = lease::end(&self.app, self.machine, rules::Ending::Released).await {
            eprintln!("Could not hand back a release's test box: {e}");
        }
    }
}
