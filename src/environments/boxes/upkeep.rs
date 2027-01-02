//! A server action can prepare a guest before the first loan. Explicit
//! maintenance waits for the current borrower without holding a model turn.
use super::{lease, manage};
use crate::{
    Api, App,
    changes::{About, What},
    conflict,
    runner::boxes as transport,
};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Task {
    Prepare,
    Update,
    Reboot,
    Cancel,
}

pub(crate) async fn schedule(app: &App, id: Uuid, revision: i64, task: Task) -> Api<()> {
    let name = match task {
        Task::Prepare => Some("prepare"),
        Task::Update => Some("update"),
        Task::Reboot => Some("reboot"),
        Task::Cancel => None,
    };
    if task == Task::Update && sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM test_boxes WHERE machine_id=$1 AND reset='snapshots')",
    ).bind(id).fetch_one(&app.db).await? {
        return Err(conflict("Send the required update to DevOps and have it replace this VM's snapshot."));
    }
    if name.is_some() {
        manage::shared_route(app, id).await?;
        manage::qualifies(app, id).await?;
    }
    let changed = sqlx::query(
        "UPDATE test_boxes b SET upkeep=$3, revision=revision+1
         FROM box_pool p WHERE b.machine_id=$1 AND b.revision=$2 AND p.machine_id=$1
           AND CASE WHEN $3::text IS NULL THEN b.upkeep IS NOT NULL ELSE
             b.live AND NOT p.paused AND b.state='idle' AND b.operation IS NULL AND b.upkeep IS NULL
             AND (b.online OR b.domain IS NOT NULL)
             AND ($3='prepare' OR b.platform='linux')
             AND ($3<>'reboot' OR b.reset='rolling') END",
    )
    .bind(id)
    .bind(revision)
    .bind(name)
    .execute(&app.db)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(conflict(
            "Refresh the test box. Updates require Linux and box restart requires rolling Linux. A queued task can be cancelled until it starts.",
        ));
    }
    lease::event(
        app,
        id,
        "upkeep",
        None,
        None,
        json!({"task": name.unwrap_or("cancel")}),
    )
    .await;
    app.changed_in(What::about(About::Machines));
    lease::poke();
    Ok(())
}

/// Move the queued request into the normal repair flow only under the
/// physical guest's claim. If a cancellation won the race, do nothing.
pub(super) async fn begin(app: &App, claim: &lease::Claim, revision: i64) -> sqlx::Result<bool> {
    let changed=sqlx::query(
        "UPDATE test_boxes b SET state='needs_look',revision=revision+1,upkeep=NULL,
            look=jsonb_build_object('reason','setup','upkeep',b.upkeep,'at',extract(epoch FROM now())::bigint)
         FROM box_pool p WHERE b.machine_id=$1 AND b.revision=$2 AND p.machine_id=$1
            AND b.upkeep IS NOT NULL AND b.live AND NOT p.paused AND b.state='idle'
            AND b.operation IS NULL AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)",
    )
    .bind(claim.0)
    .bind(revision)
    .execute(&app.db)
    .await?;
    if changed.rows_affected() != 1 {
        return Ok(false);
    }
    app.changed_in(What::about(About::Machines));
    Ok(true)
}

const BOOT: &str = r#"( IFS= read -r boot < "${SF_BOX_ROOT:-}/proc/sys/kernel/random/boot_id" && printf '%s' "$boot" )"#;

pub(super) async fn boot(target: &transport::Target) -> Option<Uuid> {
    let ran = transport::exec(target, BOOT, vec![], 128, Duration::from_secs(10))
        .await
        .ok()?;
    if ran.outcome != transport::Outcome::Exited(0) {
        return None;
    }
    Uuid::parse_str(ran.stdout.trim()).ok()
}

pub(super) async fn restarted(
    target: &transport::Target,
    before: Uuid,
) -> Result<(), &'static str> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(240);
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(3)).await;
        if boot(target).await.is_some_and(|id| id != before) {
            return Ok(());
        }
    }
    Err("The box did not return with a new boot ID. Check its power and Tailscale connection.")
}

pub(super) fn packages(guest: &transport::Facts) -> bool {
    guest.get("os").is_some_and(|os| {
        os.iter().any(|line| matches!(line.as_str(), "pm=pacman" | "pm=apt" | "pm=dnf"))
    })
}

pub(super) async fn healthy(target: &transport::Target) -> bool {
    transport::exec(
        target,
        "sh -s -- check-packages",
        include_bytes!("../../runner/boxes/repair.sh").to_vec(),
        4096,
        Duration::from_secs(120),
    )
    .await
    .is_ok_and(|r| {
        r.outcome == transport::Outcome::Exited(0)
            && r.stdout.lines().last() == Some("packages verified")
    })
}
