//! A test box for a release's own tests. It waits in the same queue as every
//! agent, and the host hands the box back with the same check.
mod prerequisites;
use super::{lease, rules};
use crate::{
    App,
    changes::{About, What},
    releases::results,
    runner::boxes::{self as transport, Outcome, Target},
};
use anyhow::Context;
pub(super) use prerequisites::Readiness;
pub(crate) use prerequisites::Requirements;
use std::{path::Path, time::Duration};
use uuid::Uuid;

/// Recheck the same sandbox the release requires after a guest policy change.
pub(super) async fn namespaces(target: &Target) -> bool {
    let sandbox = Requirements {
        platform: "linux".into(),
        arch: None,
        tools: Vec::new(),
        user_namespaces: true,
    };
    matches!(sandbox.probe(target).await, Ok(Readiness::Ready))
}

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
                "UPDATE box_leases SET heartbeat_until=now()+make_interval(secs=>$2)
                    WHERE release_id=$1 AND heartbeat_until>now() AND phase IN ('preparing','held')",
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

/// The built files, in the checkout on the box.
pub(super) const FILES: &str = ".subfloor-release";

/// Send one file into a folder in the checkout on the box.
pub(super) async fn beside(
    target: &Target,
    project: Uuid,
    folder: &str,
    file: &Path,
) -> anyhow::Result<Outcome> {
    let name = file.file_name().context("file name")?.to_string_lossy();
    let size = tokio::fs::metadata(file).await?.len();
    let dir = transport::work_dir(project);
    let ran = transport::exec_file(
        target,
        &format!(
            "( {}sf_dir {dir}; cd {dir} && sf_dir {folder} && mkdir -p {folder} && \
             rm -f -- {folder}/{file} && cat > {folder}/{file} )",
            transport::STAGING,
            file = transport::quote(&name)
        ),
        file,
        size,
        4096,
        Duration::from_secs(600 + (size >> 20)),
    )
    .await?;
    Ok(ran.outcome)
}

pub(crate) struct TestBox {
    app: App,
    project: Uuid,
    release: Uuid,
    lease: Uuid,
    needs: Option<Requirements>,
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
    needs: Option<&Requirements>,
) -> anyhow::Result<Result<TestBox, String>> {
    // Keep an unstarted request through a restart. A previous grant
    // with an observed action, on the other hand, must be returned first.
    while let Some(machine) = sqlx::query_scalar(
        "SELECT machine_id FROM box_leases l WHERE release_id=$1 AND
          (phase='releasing' OR request_id IS NULL OR EXISTS(
             SELECT FROM box_release_actions a WHERE a.release_id=$1 AND a.lease_id=l.id))",
    )
    .bind(release)
    .fetch_optional(&app.db)
    .await?
    {
        lease::end_if(app, machine, rules::Ending::RunEnded, Some(release), None).await?;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    sqlx::query(
        "INSERT INTO box_queue(lane,holder_kind,release_id,project_id,login,role,why,minutes,request_key,seen_until,
                grant_id,environment_revision,platform,arch,capabilities,user_namespaces)
         SELECT $1,'operator',$2,$3,$4,'DEV',$5,$6,$2,now(),m.grant_id,p.environment_revision,$7,$8,$9,$10
         FROM members m JOIN projects p ON p.id=m.project_id
         JOIN releases v ON v.id=$2 AND v.login=m.login AND v.project_id=m.project_id AND v.grant_id=m.grant_id
         WHERE p.id=$3 AND m.login=$4 AND v.status='running' AND v.step='test' AND NOT v.cancel_requested
         ON CONFLICT DO NOTHING",
    )
    .bind(rules::lane(login))
    .bind(release)
    .bind(project)
    .bind(login)
    .bind(why)
    .bind(rules::MAX_MINUTES as i32)
    .bind(needs.map(|r| &r.platform))
    .bind(needs.and_then(|r| r.arch.as_ref()))
    .bind(needs.map_or(&[][..], |r| r.tools.as_slice()))
    .bind(needs.is_some_and(|r| r.user_namespaces))
    .execute(&app.db)
    .await?;
    let beat = beat(app, release);
    let mut changes = app.events.subscribe();
    app.changed_in(What::about(About::Machines));
    lease::poke();
    loop {
        let row = sqlx::query_as::<_, (Uuid,Uuid,String,String,String,Option<String>)>(&format!(
            "SELECT l.id,l.machine_id,m.name,b.account,m.address,b.peer_id FROM box_leases l JOIN test_boxes b USING (machine_id)
             JOIN dev_machines m ON m.id=l.machine_id WHERE l.release_id=$1 AND l.phase='held'
             AND EXISTS (SELECT FROM box_queue q WHERE q.id=l.request_id AND q.status='held' AND q.finished_at IS NULL)
             AND EXISTS (SELECT FROM box_leases x WHERE x.id=l.id AND {})",lease::LIVE
        ))
        .bind(release)
        .fetch_optional(&app.db)
        .await?;
        if let Some((lease, machine, name, account, address, peer_id)) = row {
            return Ok(Ok(TestBox {
                app: app.clone(),
                project,
                release,
                lease,
                needs: needs.cloned(),
                machine,
                name,
                target: Target {
                    account,
                    address,
                    peer_id,
                },
                tests: Default::default(),
                _beat: beat,
            }));
        }
        let waits:bool = sqlx::query_scalar(&format!(
            "SELECT EXISTS(SELECT FROM box_queue x WHERE release_id=$1 AND finished_at IS NULL AND {})",lease::LIVE
        )).bind(release).fetch_one(&app.db).await?;
        if !waits {
            let windows = sqlx::query_scalar(
                "SELECT problem FROM box_queue WHERE release_id=$1 AND problem=$2 LIMIT 1",
            )
            .bind(release)
            .bind(lease::NOT_LENT)
            .fetch_optional(&app.db)
            .await?;
            return Ok(Err(windows.unwrap_or_else(|| {
                "The release no longer has a test box request.".into()
            })));
        }
        let _ = tokio::time::timeout(Duration::from_secs(10), changes.recv()).await;
    }
}

impl TestBox {
    /// Mark an operation before it leaves the server. An interrupted release
    /// must never run the same step again without knowing how it ended.
    async fn start(&self, action: &str, test_index: Option<i32>) -> anyhow::Result<Duration> {
        // A restart may reclaim a granted but unused lease. Check the
        // actual guest again immediately before sending the checkout.
        if let Some(needs) = &self.needs
            && action == "transfer"
        {
            anyhow::ensure!(
                matches!(needs.probe(&self.target).await, Ok(Readiness::Ready)),
                "The test box no longer meets this release's requirements."
            );
        }
        let status = transport::status().await?;
        anyhow::ensure!(
            transport::authorize(&status, &self.target).map_err(anyhow::Error::msg)?,
            "The release test box is offline."
        );
        if let Some(needs) = &self.needs {
            anyhow::ensure!(
                needs.matches_platform(&status, &self.target),
                "The test box platform changed."
            );
        }
        let remaining = sqlx::query_scalar::<_, i64>(&format!(
            "WITH reserved AS (
                UPDATE box_leases x SET uncertain=true,checkout=checkout OR $3='transfer'
                 WHERE machine_id=$1 AND release_id=$2 AND id=$5
                 AND phase='held' AND NOT uncertain AND until>clock_timestamp() AND heartbeat_until>clock_timestamp()
                 AND EXISTS(SELECT FROM box_pool WHERE machine_id=$1 AND live AND state='idle')
                 AND EXISTS(SELECT FROM box_queue q WHERE q.id=x.request_id AND q.status='held' AND q.finished_at IS NULL)
                 AND EXISTS(SELECT FROM releases v WHERE v.id=$2 AND v.step='test' AND v.grant_id=x.grant_id
                     AND NOT EXISTS(SELECT FROM box_release_actions a WHERE a.test_batch=v.test_batch
                         AND a.test_index=$4 AND (a.state IN ('started','uncertain','timed_out') OR a.code=0)))
                 AND {} RETURNING id,until
             ), admitted AS (
                INSERT INTO box_release_actions(release_id,lease_id,machine_id,action,test_batch,test_index)
                SELECT $2,r.id,$1,$3,v.test_batch,$4 FROM reserved r JOIN releases v ON v.id=$2
             ) SELECT greatest(1,extract(epoch FROM until-now())::bigint) FROM reserved",
            lease::LIVE
        ))
        .bind(self.machine).bind(self.release).bind(action).bind(test_index).bind(self.lease)
        .fetch_optional(&self.app.db)
        .await?
        .context("The release no longer holds the test box.")?;
        Ok(Duration::from_secs(remaining as u64))
    }

    async fn finished(&self, outcome: Outcome) -> sqlx::Result<Option<i32>> {
        let (state, code) = match outcome {
            Outcome::Exited(code) => ("exited", Some(code)),
            Outcome::NotStarted(_) => ("refused", None),
            Outcome::TimedOut => ("timed_out", None),
            Outcome::Uncertain => ("uncertain", None),
        };
        sqlx::query(
            "WITH receipt AS (
                UPDATE box_release_actions SET state=$3,code=$4,finished_at=now()
                WHERE lease_id=$1 AND release_id=$2 AND state='started' RETURNING lease_id)
             UPDATE box_leases SET uncertain=false WHERE id IN (SELECT lease_id FROM receipt)
                AND $3 IN ('exited','refused')",
        )
        .bind(self.lease)
        .bind(self.release)
        .bind(state)
        .bind(code)
        .execute(&self.app.db)
        .await?;
        Ok(code)
    }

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
        let _using = lease::using(self.machine).await;
        self.start("transfer", None).await?;
        let put = transport::send(&self.target, &bundle, self.project).await?;
        if self.finished(put.outcome).await? != Some(0) {
            return Ok(false);
        }
        // The test steps read the project's test files; a box that cannot
        // get them stops the release and says why.
        self.start("inputs", None).await?;
        let tests = crate::test_files::Project::of(&self.app, self.project);
        if let Some(path) =
            crate::test_files::to_box(self.machine, &self.target, &tests, repo, commit, None)
                .await?
        {
            let _ = self.tests.set(path);
        }
        self.finished(Outcome::Exited(0)).await?;
        for file in files {
            if !self.give(FILES, file).await? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn give(&self, folder: &str, file: &Path) -> anyhow::Result<bool> {
        self.start("file", None).await?;
        let sent = beside(&self.target, self.project, folder, file).await?;
        Ok(self.finished(sent).await? == Some(0))
    }

    /// One step in the checkout. Its output, how it ended (None when the box
    /// did not say) and the results it left. `earlier`: a folder with those of
    /// the last try.
    pub(crate) async fn run(
        &self,
        index: i32,
        script: &str,
        env: &[(&str, String)],
        earlier: Option<&Path>,
    ) -> anyhow::Result<(String, Option<i32>, results::Left)> {
        let _using = lease::using(self.machine).await;
        let before = format!(".subfloor-earlier-{index}");
        // Without them the step runs everything.
        let mut given = earlier.is_some();
        if let Some(dir) = earlier {
            for file in std::fs::read_dir(dir)?.flatten() {
                given = given && self.give(&before, &file.path()).await?;
            }
        }
        let remaining = self.start("test", Some(index)).await?;
        let mut line = format!(
            "{}cd {} && export",
            transport::SCRATCH,
            transport::work_dir(self.project)
        );
        for (name, value) in env {
            line += &format!(" {name}={}", transport::quote(value));
        }
        line += &format!(
            " RELEASE_FILES=\"$PWD/{FILES}\" RELEASE_RESULTS=\"$sf_work/results-{index}\""
        );
        if given {
            line += &format!(" RELEASE_EARLIER=\"$PWD/{before}\"");
        }
        if let Some(tests) = self.tests.get() {
            line += &format!(" {}=\"{tests}\"", crate::test_files::VARIABLE);
        }
        line += &format!(
            " && rm -rf \"$RELEASE_RESULTS\" && mkdir -p \"$RELEASE_RESULTS\" || exit 1\n\
             sf_code=0; ( exec /bin/sh -eu -c {} ) 3>&- || sf_code=$?\n\
             ( {} ) >&3; exit $sf_code",
            transport::quote(script),
            results::hand_over()
        );
        let ran = transport::run(
            &self.target,
            // Both streams in the order they were written. What the step left
            // comes after them, on the other stream.
            &format!("( {line} ) 3>&2 2>&1"),
            4 << 20,
            remaining,
        )
        .await?;
        let code = self.finished(ran.outcome).await?;
        let cut = if ran.truncated {
            "\n[output cut]\n"
        } else {
            ""
        };
        Ok((ran.stdout + cut, code, results::received(&ran.stderr)))
    }

    /// Hand it back. The host's check goes on by itself.
    pub(crate) async fn release(self) {
        if let Err(e) = lease::end_if(
            &self.app,
            self.machine,
            rules::Ending::Released,
            Some(self.release),
            None,
        )
        .await
        {
            eprintln!("Could not hand back a release's test box: {e}");
        }
    }
}

#[cfg(test)]
pub(super) async fn interrupted(app: &App, project: Uuid, repo: &Path) {
    let commit = transport::bundle(repo, &app.cfg.state.join("runner-scratch"))
        .await
        .unwrap()
        .commit;
    crate::releases::test_recovery(app, project, &commit).await;
    let fixture = || async {
        sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO releases(project_id,login,version,notes,prerelease,repository,status,step,started_at,grant_id)
             SELECT $1,'local','fixture','',true,'fixture','running','test',now(),grant_id FROM members
             WHERE project_id=$1 AND login='local' RETURNING id",
        ).bind(project).fetch_one(&app.db).await.unwrap()
    };
    // A replacement membership must not continue an already granted batch.
    let revoked = fixture().await;
    let held = take(
        app,
        project,
        "local",
        revoked,
        "Revoke after step one",
        None,
    )
    .await
    .unwrap()
    .unwrap();
    assert!(held.put(repo, &commit, &[]).await.unwrap());
    assert_eq!(held.run(0, "exit 0", &[], None).await.unwrap().1, Some(0));
    sqlx::query(
        "UPDATE members SET grant_id=gen_random_uuid() WHERE project_id=$1 AND login='local'",
    )
    .bind(project)
    .execute(&app.db)
    .await
    .unwrap();
    assert!(held.run(1, "exit 0", &[], None).await.is_err());
    held.release().await;
    let ran: Vec<i32> = sqlx::query_scalar(
        "SELECT test_index FROM box_release_actions WHERE release_id=$1 AND action='test'",
    )
    .bind(revoked)
    .fetch_all(&app.db)
    .await
    .unwrap();
    assert_eq!(ran, [0]);
    sqlx::query("UPDATE releases SET status='cancelled' WHERE id=$1")
        .bind(revoked)
        .execute(&app.db)
        .await
        .unwrap();
    let release = fixture().await;
    let held = wait_for_prerequisites(app, project, release).await;
    assert!(held.put(repo, &commit, &[]).await.unwrap());
    held.start("test", Some(0)).await.unwrap();
    // Simulate process loss after admission. The lease is already gone
    // by the time release recovery runs.
    held.release().await;
    tokio::time::timeout(Duration::from_secs(90), async {
        while sqlx::query_scalar("SELECT EXISTS(SELECT FROM box_leases WHERE release_id=$1)")
            .bind(release)
            .fetch_one(&app.db)
            .await
            .unwrap()
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    crate::releases::recover(app).await.unwrap();
    let states:Vec<(String,String,Option<i32>)>=sqlx::query_as(
        "SELECT v.status,a.state,a.code FROM releases v JOIN box_release_actions a ON a.release_id=v.id
         WHERE v.id=$1 ORDER BY a.id").bind(release).fetch_all(&app.db).await.unwrap();
    assert_eq!(
        states,
        [
            ("failed".into(), "exited".into(), Some(0)),
            ("failed".into(), "exited".into(), Some(0)),
            ("failed".into(), "uncertain".into(), None)
        ]
    );
    crate::releases::assert_interrupted(app, release).await;
}

/// Exercise both capability failures and retry the same waiting request.
/// Only the fixture owner changes the guest, never the release worker.
#[cfg(test)]
async fn wait_for_prerequisites(app: &App, project: Uuid, release: Uuid) -> TestBox {
    use std::{fs, os::unix::fs::PermissionsExt};
    let bin = app.cfg.state.join("boxes/box.example.ts.net/fakebin");
    let stub = |tool: &str, code: i32| {
        let file = bin.join(tool);
        let version = if tool == "bwrap" {
            "[ \"$1\" != --version ] || { echo 'bubblewrap 0.11.0'; exit 0; }\n"
        } else {
            ""
        };
        fs::write(&file, format!("#!/bin/sh\n{version}exit {code}\n")).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    };
    stub("bwrap", 1);
    let needs = Requirements {
        platform: "linux".into(),
        arch: Some(std::env::consts::ARCH.into()),
        tools: vec!["release-fixture-tool".into(), "bwrap".into()],
        user_namespaces: true,
    };
    let request = take(
        app,
        project,
        "local",
        release,
        "Interrupted release fixture",
        Some(&needs),
    );
    let repair = async {
        let mut queued = None;
        for (missing, fix) in [
            ("release-fixture-tool", "release-fixture-tool"),
            ("user_namespaces", "bwrap"),
        ] {
            let (id, tool) = loop {
                if let Some(row) = sqlx::query_as::<_, (Uuid, String)>(
                    "SELECT q.id,g.tool FROM box_queue q JOIN box_capability_gaps g ON g.queue_id=q.id
                     JOIN test_boxes b ON b.machine_id=g.machine_id
                     WHERE q.release_id=$1 AND q.status='blocked' AND b.state='idle'
                        AND g.recheck_at>now() AND NOT EXISTS(SELECT FROM box_matches m WHERE m.queue_id=q.id)
                        AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
                        AND NOT EXISTS(SELECT FROM box_release_actions WHERE release_id=$1)",
                )
                .bind(release)
                .fetch_optional(&app.db)
                .await
                .unwrap()
                {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            };
            assert_eq!(tool, missing);
            assert_eq!(*queued.get_or_insert(id), id);
            assert_eq!(super::looks(app).await.unwrap(), ["capability"]);
            stub(fix, 0);
            // Advance only this request's observation clock. The real
            // admission path must prove each prerequisite before transfer.
            sqlx::query("UPDATE box_capability_gaps SET recheck_at=now() WHERE queue_id=$1")
                .bind(id)
                .execute(&app.db)
                .await
                .unwrap();
            lease::poke();
        }
    };
    let (held, ()) = tokio::time::timeout(Duration::from_secs(45), async {
        tokio::join!(request, repair)
    })
    .await
    .unwrap();
    assert!(super::looks(app).await.unwrap().is_empty());
    held.unwrap().unwrap()
}
