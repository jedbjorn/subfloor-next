//! Select the pool snapshot, with read compatibility for existing images.
use super::lease;
use crate::{
    Api, App,
    changes::{About, What},
    conflict,
    runner::boxes::hypervisor::Snapshot,
};
use serde_json::json;
use uuid::Uuid;

pub(super) const NO_READY: &str = "This project has no older Ready image. Use the pool snapshot.";

/// The image a lease starts from.
pub(super) struct Start {
    pub snapshot: Snapshot,
    pub kind: &'static str,
    pub base_gen: Option<i32>,
}

/// The project's Ready image when asked for and still there, else Fresh.
pub(super) async fn start(
    app: &App,
    machine: Uuid,
    project: Option<Uuid>,
    ready: bool,
) -> sqlx::Result<Option<Start>> {
    let row = sqlx::query_as::<_, (String, bool, Option<i32>, i32)>(
        "SELECT snapshot,true AS ready,base_gen,2 AS priority FROM box_current_ready
         WHERE machine_id=$1 AND project_id=$2 AND $3
         UNION ALL SELECT snapshot,false,gen,CASE WHEN kind='fresh' THEN 1 ELSE 0 END FROM box_images
         WHERE machine_id=$1 AND kind IN ('fresh','recovery') AND state='current'
         ORDER BY priority DESC LIMIT 1",
    )
    .bind(machine)
    .bind(project)
    .bind(ready)
    .fetch_optional(&app.db)
    .await?;
    Ok(row.and_then(|(name, ready, base_gen, _)| {
        Some(Start {
            snapshot: Snapshot::parse(&name)?,
            kind: if ready { "ready" } else { "fresh" },
            base_gen,
        })
    }))
}

/// The owner's way back when a Fresh image turned out bad: the one before it
/// becomes current again.
pub(super) async fn previous(app: &App, machine: Uuid) -> Api<()> {
    let mut tx = app.db.begin().await?;
    let swap = |from: &'static str, to: &'static str| {
        sqlx::query(
            "UPDATE box_images SET state=$3 WHERE machine_id=$1 AND kind='fresh' AND state=$2
                AND proven_at IS NOT NULL",
        )
        .bind(machine)
        .bind(from)
        .bind(to)
    };
    swap("current", "candidate").execute(&mut *tx).await?;
    if swap("previous", "current")
        .execute(&mut *tx)
        .await?
        .rows_affected()
        != 1
    {
        return Err(conflict("There is no earlier Fresh image."));
    }
    swap("candidate", "previous").execute(&mut *tx).await?;
    tx.commit().await?;
    lease::event(app, machine, "owner_previous", None, None, json!({})).await;
    app.changed_in(What::about(About::Machines));
    Ok(())
}

/// The return behavior and what to do when the snapshot needs an update.
pub(super) fn notes(ready: bool, hours: Option<i64>, behind: bool) -> Vec<String> {
    let image = if ready {
        "legacy Ready image"
    } else {
        "pool snapshot"
    };
    let age = match hours {
        None => String::new(),
        Some(h) if h < 48 => format!(" The snapshot was last checked {h} hours ago."),
        Some(h) => format!(" The snapshot was last checked {} days ago.", h / 24),
    };
    let mut notes = vec![
        format!("This VM resets to its {image} on return.{age}"),
        "Bring back results before returning the box. Send any snapshot update to DevOps with the commands and checks.".into(),
    ];
    if behind {
        notes.push("The pool snapshot is newer than this legacy Ready image.".into());
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_describe_return_and_handover() {
        let snapshot = notes(false, Some(3), false);
        assert!(
            snapshot[0].contains("pool snapshot") && snapshot[0].ends_with("checked 3 hours ago.")
        );
        assert!(snapshot[1].contains("to DevOps") && snapshot.len() == 2);
        let ready = notes(true, Some(24 * 20), true);
        assert!(
            ready[0].contains("legacy Ready image") && ready[0].ends_with("checked 20 days ago.")
        );
        assert!(ready[2].contains("newer"));
        assert!(notes(false, None, false)[0].ends_with("on return."));
    }
}
