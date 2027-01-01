//! Host-run server DevOps. A finding keeps the machine out of circulation.
//! Only a fixed guest operation can run here, under the same reservation
//! as a grant. Periodic observations never repeat an interrupted command.
use super::{images, lease, manage, power, snapshot, upkeep};
use crate::{
    App,
    changes::{About, What},
    runner::boxes::{self as transport, Fingerprint, Outcome, Target},
};
use serde_json::json;
use std::{sync::LazyLock, time::Duration};
use tokio::sync::Semaphore;
use uuid::Uuid;

mod desktop;

const SCRIPT: &[u8] = concat!(
    include_str!("../../runner/boxes/desktop.sh"),
    "\n",
    include_str!("../../runner/boxes/repair.sh")
)
.as_bytes();
const UNKNOWN: &str = "The setup command did not report back. Check its result and any running package manager on the guest before rechecking.";
pub(super) const OFFLINE: &str =
    "The test box is offline. Start it and check that Tailscale is connected.";
pub(super) const PRIVATE: &str = "The host could not verify removal of private guest files. Check the workspace and the runner lock.";
const IMAGE: &str =
    "The managed repair could not be verified after reset. Check the VM and its Fresh image.";
const STALE: &str = "The machine or its designation changed during setup.";

// Keep the set of known commands distinct from the ability to install them.
// A guest can already have an executable the host cannot install there.
const COMMON: &[&str] = &[
    "git",
    "tar",
    "python3",
    "curl",
    "jq",
    "rg",
    "shellcheck",
    "cmake",
    "ninja",
    "make",
    "gcc",
    "cc",
    "rustc",
    "cargo",
    "node",
    "npm",
    "psql",
    "pg_config",
    "createdb",
    "pg_isready",
    "initdb",
    "pg_ctl",
    "ffmpeg",
    "pkg-config",
];
const LINUX_ONLY: &[&str] = &["bwrap", "chromium", "Xvfb"];

pub(crate) fn supported(tool: &str) -> bool {
    COMMON.contains(&tool) || LINUX_ONLY.contains(&tool)
}

pub(crate) fn installable(platform: &str, tool: &str) -> bool {
    match platform {
        "linux" => supported(tool),
        "macos" => COMMON.contains(&tool),
        _ => false,
    }
}

/// Missing, present and unknown are distinct. A lost contact never warrants
/// installing anything. Executable names from a queue are single arguments.
pub(crate) async fn missing(target: &Target, tool: &str) -> Result<bool, &'static str> {
    let cmd = format!(
        "( if command -v {} >/dev/null 2>&1; then exit 0; else exit 42; fi )",
        transport::quote(tool)
    );
    let ran = transport::exec(target, &cmd, vec![], 4096, Duration::from_secs(30)).await;
    match ran.map(|r| r.outcome) {
        Ok(Outcome::Exited(0)) => Ok(false),
        Ok(Outcome::Exited(42)) => Ok(true),
        Ok(Outcome::NotStarted(fault)) => Err(lease::unreached(fault, lease::NO_ANSWER)),
        _ => Err(lease::NO_ANSWER),
    }
}

/// A repaired program must actually run from the account's normal path.
/// Never invoke an unknown program, even with a seemingly harmless option.
pub(super) async fn verified(target: &Target, tool: &str) -> bool {
    if tool == "user_namespaces" {
        return super::release::namespaces(target).await;
    }
    if !supported(tool) {
        return missing(target, tool).await == Ok(false);
    }
    let option = match tool {
        "Xvfb" => "-help",
        "ffmpeg" => "-version",
        _ => "--version",
    };
    let cmd = format!("( {} {option} )", transport::quote(tool));
    transport::exec(target, &cmd, vec![], 4096, Duration::from_secs(30))
        .await
        .is_ok_and(|r| {
            r.outcome == Outcome::Exited(0)
                && (!r.stdout.trim().is_empty() || !r.stderr.trim().is_empty())
        })
}

/// No model admission, personal slot or chat is needed. Bound concurrent
/// guest maintenance independently so a waiting check cannot hold its slot.
static SLOTS: LazyLock<Semaphore> =
    LazyLock::new(|| Semaphore::new(crate::scheduler::settings().checks));

pub(super) async fn poll(app: &App) -> sqlx::Result<()> {
    let due = sqlx::query_as::<_, (Uuid, i64, bool, Option<i32>)>(
        "SELECT b.machine_id,b.revision,b.state='idle',(b.look->>'retry_minutes')::int FROM test_boxes b JOIN box_pool p USING(machine_id)
         LEFT JOIN box_repairs r ON r.machine_id=b.machine_id AND r.revision=b.revision
         WHERE b.live AND NOT p.paused AND b.operation IS NULL AND b.platform<>'windows'
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
           AND ((b.state='idle' AND b.upkeep IS NOT NULL) OR
             (b.state='needs_look' AND b.reset='rolling' AND NOT b.look ? 'devops'
               AND b.look->>'reason' IN ('changes','unreachable')
               AND (b.look->>'at')::bigint + 60*(b.look->>'retry_minutes')::int <= extract(epoch FROM now())) OR
             (b.state='needs_look' AND b.look->>'reason' IN ('access','setup','capability')
               AND NOT b.look ? 'devops' AND b.look->>'ending' IS NULL
               AND (r.machine_id IS NULL OR r.observed_at IS NULL OR r.next_probe<=now()
                 AND (b.online OR b.domain IS NOT NULL AND r.observed_at<=now()-interval '1 hour'))))
         ORDER BY r.opened_at NULLS FIRST,b.machine_id",
    )
    .fetch_all(&app.db)
    .await?;
    for (machine, revision, scheduled, retry) in due {
        let Ok(slot) = SLOTS.try_acquire() else { break };
        let reserved = if scheduled {
            manage::reserve(app, machine).await
        } else {
            manage::reserve_repair(app, machine).await
        };
        let Ok(claim) = reserved else { continue };
        if scheduled && !upkeep::begin(app, &claim, revision).await? {
            continue;
        }
        let app = app.clone();
        tokio::spawn(async move {
            let _slot = slot;
            if let Some(minutes) = retry {
                if let Err(e) = recheck_return(&app, &claim, revision, minutes).await {
                    eprintln!("Could not recheck returned test box: {}", e.1);
                }
                return;
            }
            if let Err(e) = recover(&app, &claim).await {
                eprintln!("Could not finish test box setup: {e}");
            }
        });
    }
    Ok(())
}

/// Consume a scheduled observation before connecting. A lost connection
/// or a restart must not loop on the same slot. Never run setup on residue.
async fn recheck_return(
    app: &App,
    claim: &lease::Claim,
    revision: i64,
    minutes: i32,
) -> crate::Api<()> {
    let stopped = sqlx::query_scalar::<_, bool>(
        "UPDATE test_boxes SET look=CASE $3::int
             WHEN 1 THEN look || jsonb_build_object('retry_minutes',5)
             WHEN 5 THEN look || jsonb_build_object('retry_minutes',15)
             ELSE look - 'retry_minutes' END
         WHERE machine_id=$1 AND revision=$2 AND live AND state='needs_look' AND reset='rolling'
           AND NOT look ? 'devops' AND look->>'reason' IN ('changes','unreachable')
           AND (look->>'retry_minutes')::int=$3
         RETURNING coalesce(look->>'ending'='run_ended',false)",
    )
    .bind(claim.0)
    .bind(revision)
    .bind(minutes)
    .fetch_optional(&app.db)
    .await?;
    if let Some(stopped) = stopped {
        manage::recheck_guest(app, claim, revision, true, !stopped).await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Finding {
    machine: Uuid,
    revision: i64,
    reason: String,
    tools: Vec<String>,
    platform: String,
    managed: bool,
    upkeep: Option<String>,
    #[sqlx(flatten)]
    target: Target,
    previous: Option<String>,
}

/// The lease has already been returned or refused. The claim stays held
/// until the host has verified the result, even if a waiting caller exits.
pub(crate) async fn recover(app: &App, claim: &lease::Claim) -> sqlx::Result<bool> {
    let machine = claim.0;
    let mut tx = app.db.begin().await?;
    let Some(finding) = sqlx::query_as::<_, Finding>(
        "SELECT b.machine_id AS machine,b.revision,b.platform,b.look->>'reason' AS reason,
            ARRAY(SELECT jsonb_array_elements_text(b.look->'residue')
                  WHERE b.look->>'reason'='capability') AS tools,
            b.reset='snapshots' AS managed,b.look->>'upkeep' AS upkeep,b.peer_id,b.account,d.address,r.outcome AS previous
         FROM test_boxes b JOIN dev_machines d ON d.id=b.machine_id
         JOIN box_pool p ON p.machine_id=b.machine_id
         LEFT JOIN box_repairs r ON r.machine_id=b.machine_id AND r.revision=b.revision
         WHERE b.machine_id=$1 AND b.live AND NOT p.paused AND b.operation IS NULL
           AND b.state='needs_look' AND b.look->>'reason' IN ('access','setup','capability')
           AND NOT b.look ? 'devops' AND b.look->>'ending' IS NULL
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
         FOR UPDATE OF b",
    )
    .bind(machine)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(false);
    };
    sqlx::query(
        "INSERT INTO box_repairs(machine_id,revision,reason,tools)
         VALUES($1,$2,$3,$4) ON CONFLICT(machine_id,revision)
         DO UPDATE SET outcome=CASE WHEN box_repairs.outcome='started' THEN 'uncertain'
                                    ELSE box_repairs.outcome END",
    )
    .bind(machine)
    .bind(finding.revision)
    .bind(&finding.reason)
    .bind(&finding.tools)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE test_boxes SET look=look||'{\"repair\":\"working\"}'::jsonb
                 WHERE machine_id=$1 AND look->>'repair' IS NULL",
    )
    .bind(machine)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let result = finding.run(app).await;
    let mut tx = app.db.begin().await?;
    let ok = result.is_ok();
    let mut changed = true;
    // Nothing was started, so an image can be tried again too.
    let short = result
        .as_ref()
        .err()
        .is_some_and(|note| note == snapshot::Stop::Memory.message());
    match result {
        Ok(after) => {
            let saved = sqlx::query(
                "UPDATE test_boxes SET state='idle',look=NULL,reference=$3,os=$4,
                    checked_at=now(),revision=revision+1,
                    cleanup=jsonb_strip_nulls(jsonb_build_object('result','clean','at',extract(epoch FROM now())::bigint,
                                                               'upkeep',look->>'upkeep'))
                 WHERE machine_id=$1 AND revision=$2 AND state='needs_look' AND live
                    AND operation IS NULL AND peer_id=$5 AND account=$6",
            ).bind(machine).bind(finding.revision).bind(json!(after)).bind(json!(after.get("os")))
                .bind(&finding.target.peer_id).bind(&finding.target.account).execute(&mut *tx).await?;
            if saved.rows_affected() != 1 {
                return Ok(false);
            }
            sqlx::query(
                "UPDATE box_queue q SET problem=NULL WHERE last_machine=$1 AND status='blocked'
                    -- One refused for this again and again waits (`lease::refuse`).
                    AND NOT EXISTS(SELECT FROM box_capability_gaps g WHERE g.queue_id=q.id
                        AND g.machine_id=$1 AND g.cause IS NOT NULL AND g.recheck_at>now())",
            )
            .bind(machine)
            .execute(&mut *tx)
            .await?;
        }
        Err(note) => {
            let update = sqlx::query(
                "UPDATE test_boxes SET look=look||jsonb_build_object('repair','blocked','note',$3::text,
                    'login_refused',$4::boolean)
                 WHERE machine_id=$1 AND revision=$2 AND state='needs_look'
                  AND (look->>'repair' IS DISTINCT FROM 'blocked' OR look->>'note' IS DISTINCT FROM $3)",
            ).bind(machine).bind(finding.revision).bind(&note).bind(note == lease::NOT_LET_IN)
                .execute(&mut *tx).await?;
            changed = update.rows_affected() > 0;
            // Keep each request private. The actual finding is for the owner.
            sqlx::query(
                "UPDATE box_queue SET problem=$2 WHERE status IN ('waiting','blocked')
                         AND (machine_id=$1 OR last_machine=$1) AND problem IS DISTINCT FROM $2",
            )
            .bind(machine)
            .bind(lease::NEEDS_LOOK)
            .execute(&mut *tx)
            .await?;
        }
    }
    // The longer it lasts, the longer until the next look: a quarter of that.
    sqlx::query(
        "UPDATE box_repairs SET observed_at=now(),verified_at=CASE WHEN $3 THEN now() END,
            next_probe=CASE WHEN $3 OR outcome IN ('uncertain','timed_out') OR $4 THEN NULL
                ELSE now()+greatest(CASE reason WHEN 'access' THEN interval '10 seconds' ELSE interval '1 minute' END,
                    least((now()-opened_at)/4,interval '15 minutes')) END
         WHERE machine_id=$1 AND revision=$2",
    ).bind(machine).bind(finding.revision).bind(ok).bind(finding.managed && !short).execute(&mut *tx).await?;
    tx.commit().await?;
    if changed {
        app.changed_in(What::about(About::Machines));
    }
    Ok(ok)
}

impl Finding {
    async fn run(&self, app: &App) -> Result<Fingerprint, String> {
        if matches!(
            self.previous.as_deref(),
            Some("started" | "uncertain" | "timed_out")
        ) {
            return Err(UNKNOWN.into());
        }
        let target = &self.target;
        let status = transport::status().await.map_err(|_| lease::NO_CLIENT)?;
        let online = transport::authorize(&status, target)?;
        let vm = if self.managed {
            // Always start from the host's clean Fresh image. A project
            // image, failed checkout or an already-running disk is unsafe.
            let vm = snapshot::Vm::load(app, self.machine)
                .await
                .ok()
                .flatten()
                .ok_or(IMAGE)?;
            self.reset(app, &vm).await?;
            snapshot::boot(app, &vm, target, None)
                .await
                .map_err(|_| IMAGE)?
                .map_err(|stop| match stop {
                    snapshot::Stop::Memory => stop.message(),
                    _ => IMAGE,
                })?;
            Some(vm)
        } else {
            match power::wake(app, self.machine, target)
                .await
                .map_err(|_| OFFLINE)?
            {
                Ok(started) if online || started => None,
                Ok(_) => return Err(OFFLINE.into()),
                Err(stop) => return Err(stop.message().into()),
            }
        };
        let before = self.observe().await?;
        let mut actions = self.actions(&before).await?;
        let mut boot = None;
        let update = self.upkeep.as_deref() == Some("update");
        if update {
            if !upkeep::packages(&before) {
                return Err("The host could not read the guest package inventory. Check the package manager.".into());
            }
            actions.push("update".to_owned());
        } else if self.upkeep.as_deref() == Some("reboot") {
            if let Some(gap) = manage::setup_gap(&before) {
                return Err(gap.into());
            }
            boot = Some(
                upkeep::boot(target)
                    .await
                    .ok_or("Check the guest's Linux boot ID before restarting.")?,
            );
            actions.push("reboot".to_owned());
        }
        if !actions.is_empty() {
            // Only a confirmed refusal before dispatch leaves a command
            // eligible. The next successful observation can then start it.
            if self.previous.as_deref().is_some_and(|s| s != "refused") {
                return Err(format!(
                    "Guest setup did not supply {}. Check the package manager and the box account's PATH.",
                    actions.join(", ")
                ));
            }
            self.act(app, &actions).await?;
        }
        if let Some(id) = boot {
            upkeep::restarted(target, id).await?;
        }
        if lease::tidy(app, self.machine, target, None, None)
            .await
            .map_err(|_| PRIVATE)?
            .is_some()
        {
            return Err(PRIVATE.into());
        }
        let after = self.observe().await?;
        if let Some(gap) = manage::setup_gap(&after) {
            return Err(gap.into());
        }
        for tool in &self.tools {
            if !verified(target, tool).await {
                return Err(format!(
                    "The host could not run {tool} after setup. Check its installation and the box account's PATH."
                ));
            }
        }
        if update && (!upkeep::packages(&after) || !upkeep::healthy(target).await) {
            return Err("The package update finished, but the independent package check failed. Check the guest package database.".into());
        }
        if let Some(vm) = vm {
            // A successful no-op update must not replace the Fresh image.
            if !actions.is_empty()
                && !(update && actions.len() == 1 && before.get("pkg") == after.get("pkg"))
            {
                let proof = transport::Update::prove(target, &before, &after)
                    .await
                    .ok_or(IMAGE)?;
                images::maintenance(app, &vm, target, &proof, &after, &self.tools)
                    .await
                    .map_err(|_| IMAGE)?
                    .map_err(|_| IMAGE)?;
            }
            self.reset(app, &vm).await?;
        }
        Ok(after)
    }

    async fn reset(&self, app: &App, vm: &snapshot::Vm) -> Result<(), &'static str> {
        let fresh = snapshot::image(app, self.machine, "fresh")
            .await
            .ok()
            .flatten()
            .ok_or(IMAGE)?;
        snapshot::reset(app, vm, &fresh, None)
            .await
            .map_err(|_| IMAGE)?
            .map_err(|_| IMAGE)
    }

    async fn observe(&self) -> Result<Fingerprint, &'static str> {
        let fp = transport::fingerprint(&self.target)
            .await
            .map_err(|f| lease::unreached(f, lease::NO_ANSWER))?;
        if !transport::credentials(&fp).is_empty() {
            return Err(snapshot::CREDENTIALS);
        }
        if !fp.get("access").is_some_and(|s| s.contains("admin")) {
            return Err(snapshot::SUDO);
        }
        Ok(fp)
    }

    async fn actions(&self, before: &Fingerprint) -> Result<Vec<String>, String> {
        let mut actions = Vec::new();
        let access = before.get("access").ok_or(snapshot::SUDO)?;
        if !access.contains("startup")
            && before.get("os").is_some_and(|s| s.contains("init=systemd"))
        {
            actions.push("startup".to_owned());
        }
        if desktop::needed(before, self.managed, self.previous.as_deref())? {
            actions.push("desktop".to_owned());
        }
        let mut tools = self.tools.clone();
        if !access.contains("tools") {
            tools.extend(["git".into(), "tar".into()]);
        }
        for tool in tools {
            if tool == "user_namespaces" {
                if super::release::namespaces(&self.target).await {
                    continue;
                }
                return Err("The guest denied the sandbox probe. Check Bubblewrap and the guest's user namespace policy.".into());
            }
            if !actions.contains(&tool) && missing(&self.target, &tool).await? {
                if !installable(&self.platform, &tool) {
                    return Err(format!(
                        "The guest lacks {tool}. The host has no supported installer for it. Install it on the box account's PATH."
                    ));
                }
                actions.push(tool);
            }
        }
        Ok(actions)
    }

    async fn act(&self, app: &App, actions: &[String]) -> Result<(), String> {
        // Persist intent before dispatch. If the server vanishes after this
        // point a replacement worker must report uncertainty, never rerun.
        let started = sqlx::query(
            "UPDATE box_repairs r SET outcome='started',action=$3
             FROM box_pool p JOIN test_boxes b USING(machine_id)
             WHERE r.machine_id=$1 AND r.revision=$2 AND (r.outcome IS NULL OR r.outcome='refused')
             AND p.machine_id=$1 AND p.live AND NOT p.paused AND b.revision=$2
             AND b.operation IS NULL AND b.state='needs_look' AND b.peer_id=$4 AND b.account=$5",
        )
        .bind(self.machine)
        .bind(self.revision)
        .bind(actions)
        .bind(&self.target.peer_id)
        .bind(&self.target.account)
        .execute(&app.db)
        .await
        .map_err(|_| STALE)?;
        if started.rows_affected() != 1 {
            return Err(STALE.into());
        }
        let args = actions
            .iter()
            .map(|s| transport::quote(s))
            .collect::<Vec<_>>()
            .join(" ");
        let command = format!("sh -s -- {args}");
        let ran = transport::exec(
            &self.target,
            &command,
            SCRIPT.to_vec(),
            4096,
            Duration::from_secs(900),
        )
        .await;
        let (state, code, error) = match ran.map(|r| r.outcome) {
            Ok(Outcome::Exited(code)) => ("exited", Some(code), (code!=0).then(||
                format!("Guest setup for {} exited {code}. Check the guest package manager, available packages and unattended sudo.", actions.join(", ")))),
            Ok(Outcome::NotStarted(f)) => ("refused", None, Some(lease::unreached(f, lease::NO_ANSWER).to_string())),
            Ok(Outcome::TimedOut) => ("timed_out", None, Some(UNKNOWN.to_string())),
            Ok(Outcome::Uncertain) | Err(_) => ("uncertain", None, Some(UNKNOWN.to_string())),
        };
        sqlx::query(
            "UPDATE box_repairs SET outcome=$3,code=$4 WHERE machine_id=$1 AND revision=$2",
        )
        .bind(self.machine)
        .bind(self.revision)
        .bind(state)
        .bind(code)
        .execute(&app.db)
        .await
        .map_err(|_| UNKNOWN)?;
        if let Some(error) = error {
            if actions.iter().any(|action| action == "desktop")
                && let Some(message) = code.and_then(desktop::failure)
            {
                return Err(message.into());
            }
            return Err(error);
        }
        Ok(())
    }
}

/// A known check prerequisite was independently observed to be missing.
/// The caller owns the physical guest, and the previous lease is gone.
pub(crate) async fn prerequisites(
    app: &App,
    claim: &lease::Claim,
    tools: &[String],
) -> sqlx::Result<bool> {
    // Check the physical guest in the same statement that opens the
    // finding. Its live platform can differ from a saved dev alias.
    let platforms: Vec<_> = ["linux", "macos"]
        .into_iter()
        .filter(|platform| tools.iter().all(|tool| installable(platform, tool)))
        .collect();
    if tools.is_empty() || platforms.is_empty() {
        return Ok(false);
    }
    let marked = sqlx::query(
        "UPDATE test_boxes b SET state='needs_look',revision=revision+1,
            look=jsonb_build_object('reason','capability','residue',$2::text[],
                'at',extract(epoch FROM now())::bigint)
         WHERE machine_id=$1 AND live AND state='idle' AND operation IS NULL AND b.platform=ANY($3)
           AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)",
    )
    .bind(claim.0)
    .bind(tools)
    .bind(&platforms)
    .execute(&app.db)
    .await?;
    if marked.rows_affected() != 1 {
        return Ok(false);
    }
    recover(app, claim).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn installer_support_matches_each_package_manager() {
        let mut mapped = BTreeSet::new();
        for line in include_str!("../../runner/boxes/repair.sh").lines() {
            let Some((names, packages)) = line.trim().split_once(") package ") else {
                continue;
            };
            let packages: Vec<_> = packages
                .strip_suffix(" ;;")
                .unwrap()
                .split_whitespace()
                .collect();
            assert_eq!(packages.len(), 4, "{line}");
            for name in names.split('|') {
                assert!(mapped.insert(name), "{line}");
                for package in &packages[..3] {
                    assert_eq!(installable("linux", name), *package != "-", "{line}");
                }
                assert_eq!(installable("macos", name), packages[3] != "-", "{line}");
                assert!(!installable("windows", name) && !installable("unknown", name));
            }
        }
        assert_eq!(mapped, COMMON.iter().chain(LINUX_ONLY).copied().collect());
    }
}
