//! Only an explicit repeatable check can resume. Its private checkout and
//! arguments live in this request, never in the durable repair queue.
use super::{Caller, lease, may_take, repair, transport};
use crate::{Api, bad, conflict, denied, runner};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use uuid::Uuid;

const CHANGED: &str = "The candidate or request changed. The host did not repeat the check.";

pub(super) struct Candidate<'a> {
    repo: &'a Path,
    machine: Uuid,
    key: Uuid,
    peer: String,
    account: String,
    bundle: transport::Bundle,
}

impl Candidate<'_> {
    pub(super) async fn verify(&self, caller: &Caller) -> Api<()> {
        let (role, kind, path) = caller.facts().await?;
        if Path::new(&path) != self.repo || !may_take(&role, &kind) {
            return Err(denied());
        }
        let base = if self.bundle.uncommitted {
            format!("{}^", self.bundle.commit)
        } else {
            self.bundle.commit.clone()
        };
        let resolve =
            async |rev: &str| transport::git_line(self.repo, &["rev-parse", "--verify", rev]).await;
        let (Ok(parent), Ok(head), Ok(tree)) = (
            resolve(&base).await,
            resolve("HEAD").await,
            resolve(&format!("{}^{{tree}}", self.bundle.commit)).await,
        ) else {
            return Err(conflict(CHANGED));
        };
        if head != parent || !runner::worktree_is(self.repo, &tree).await {
            return Err(conflict(CHANGED));
        }
        let valid = sqlx::query_scalar::<_, bool>(&format!(
            "SELECT EXISTS(SELECT FROM box_queue x JOIN test_boxes b ON b.machine_id=$3
              WHERE x.run_id=$1 AND x.request_key=$2 AND x.finished_at IS NULL
                AND b.live AND b.peer_id=$4 AND b.account=$5 AND {})",
            lease::LIVE
        ))
        .bind(caller.run)
        .bind(self.key)
        .bind(self.machine)
        .bind(&self.peer)
        .bind(&self.account)
        .fetch_one(&caller.app.db)
        .await?;
        if !valid {
            return Err(conflict(CHANGED));
        }
        Ok(())
    }

    pub(super) async fn send(
        &self,
        caller: &Caller,
        machine: Uuid,
        target: &transport::Target,
    ) -> Api<()> {
        if machine != self.machine {
            return Err(conflict(CHANGED));
        }
        self.verify(caller).await?;
        let marked = sqlx::query(
            "UPDATE box_leases SET checkout=true WHERE run_id=$1 AND request_key=$2 AND phase='held' AND NOT uncertain",
        ).bind(caller.run).bind(self.key).execute(&caller.app.db).await?;
        if marked.rows_affected() != 1 {
            return Err(conflict(CHANGED));
        }
        let record = caller.record(machine, "Send check candidate").await?;
        let sent = transport::send(target, &self.bundle, caller.project).await;
        caller
            .receipt(record, sent.as_ref().ok().map(|r| &r.outcome))
            .await;
        if !sent.is_ok_and(|r| r.outcome == transport::Outcome::Exited(0)) {
            caller.uncertain(machine, "uncertain").await?;
            return Err(conflict(
                "Could not confirm the checkout. The check did not run.",
            ));
        }
        Ok(())
    }

    async fn wait(&self, caller: &Caller, seconds: i64) -> Api<()> {
        let mut events = caller.app.events.subscribe();
        tokio::time::timeout(Duration::from_secs(seconds.max(1) as u64), async {
            loop {
                let status = sqlx::query_scalar::<_, String>(&format!(
                    "SELECT x.status FROM box_queue x WHERE x.run_id=$1 AND x.request_key=$2
                     AND x.finished_at IS NULL AND {}",
                    lease::LIVE
                ))
                .bind(caller.run)
                .bind(self.key)
                .fetch_optional(&caller.app.db)
                .await?
                .ok_or_else(|| conflict(CHANGED))?;
                if status == "held" {
                    return Ok(());
                }
                let _ = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
            }
        })
        .await
        .map_err(|_| conflict("The remaining lease time passed before a retry was possible."))?
    }
}

impl Caller {
    pub(super) async fn check(
        &self,
        worktree: &str,
        requires: String,
        argv: Vec<String>,
        timeout: Option<i64>,
    ) -> Api<Value> {
        if !repair::supported(&requires) {
            return Err(bad("Use one supported executable for a repeatable check."));
        }
        let (machine, key, peer, account, platform, seconds) = sqlx::query_as::<_, (Uuid, Uuid, String, String, String, i64)>(&format!(
            "SELECT x.machine_id,x.request_key,b.peer_id,b.account,b.platform,extract(epoch FROM x.until-now())::bigint
             FROM box_leases x JOIN test_boxes b USING(machine_id)
             WHERE x.run_id=$1 AND x.phase='held' AND NOT {} AND {}", lease::UNCERTAIN,lease::LIVE
        )).bind(self.run).fetch_optional(&self.app.db).await?
            .ok_or_else(|| conflict("A repeatable check needs a held box with no uncertain command."))?;
        let repo = Path::new(worktree);
        let bundle = transport::bundle(repo, &self.app.cfg.state.join("runner-scratch"))
            .await
            .map_err(|_| conflict("Could not prepare the checkout for the check."))?;
        let candidate = Candidate {
            repo,
            machine,
            key,
            peer,
            account,
            bundle,
        };
        let first = self.run_once(&argv, timeout, Some(&candidate)).await?;
        if first["state"] != "exited"
            || first["exit_code"] != 127
            || !repair::installable(&platform, &requires)
            || !first["output"]["stderr"].as_str().is_some_and(|s| {
                s.lines().any(|line| {
                    line.ends_with(&format!(": {requires}: not found"))
                        || line.ends_with(&format!(": {requires}: command not found"))
                })
            })
        {
            return Ok(first);
        }
        // Exclude concurrent commands while checking the actual guest and
        // returning the failed loan. A later borrower gets a fresh grant.
        let claim = lease::Claim::take(machine).ok_or_else(|| conflict(super::manage::BUSY))?;
        {
            let _exclusive = lease::activity(machine).write_owned().await;
            candidate.verify(self).await?;
            let (held, target, _) = self.holding().await?;
            if held != machine || repair::missing(&target, &requires).await != Ok(true) {
                return Ok(first);
            }
            let released = sqlx::query(&format!(
                "UPDATE box_leases x SET phase='releasing',ending='released',retry_tool=$3
                 WHERE x.run_id=$1 AND x.request_key=$2 AND x.phase='held' AND x.until>now()
                 AND x.heartbeat_until>now() AND NOT {} AND {}",
                lease::UNCERTAIN,
                lease::LIVE
            ))
            .bind(self.run)
            .bind(key)
            .bind(&requires)
            .execute(&self.app.db)
            .await?;
            if released.rows_affected() != 1 {
                return Err(conflict(CHANGED));
            }
        }
        let released = lease::release(&self.app, &claim, false)
            .await
            .map_err(|_| conflict(lease::NEEDS_LOOK))?;
        if !matches!(released, lease::Released::Clean | lease::Released::Reset) {
            return Ok(first);
        }
        let retry = async {
            candidate.verify(self).await?;
            if !repair::prerequisites(&self.app, &claim, &[requires]).await? {
                return Err(conflict(
                    "Guest setup could not be verified. The check was not repeated.",
                ));
            }
            candidate.verify(self).await?;
            drop(claim);
            candidate.wait(self, seconds).await?;
            let mut answer = self.run_once(&argv, timeout, Some(&candidate)).await?;
            answer["retried"] = json!(true);
            Ok(answer)
        }
        .await;
        if retry.is_err() {
            let _ = self.cancel(key).await;
        }
        retry
    }
}
