//! What DevOps does without being asked: it cleans a test box a run left
//! something on, and answers a project that asks for a machine. The host only
//! starts the turn, once per finding; what such a turn may do is decided in
//! src/environments/operations. The owner sees it in the DevOps chats, and is
//! asked only when DevOps could not finish.
use crate::{
    App,
    ops::{Cause, Place},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
use uuid::Uuid;

pub(crate) async fn tick(app: &App) {
    let mut started = done("the test boxes", boxes(app).await);
    started |= done("the machine requests", requests(app).await);
    if started {
        app.changed();
        crate::scheduler::wake();
    }
}

/// Whether DevOps was started on `what`. A failure is tried again with the
/// next tick, holds up nothing else and is logged once, until it changes.
fn done(what: &str, result: anyhow::Result<bool>) -> bool {
    static FAILED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);
    let said = result.as_ref().err().map(|e| format!("{e:#}"));
    if news(&mut FAILED.lock().unwrap(), what, said.as_deref())
        && let Some(e) = said
    {
        eprintln!("Could not start DevOps on {what}: {e}");
    }
    result.unwrap_or(false)
}

fn news(failed: &mut HashMap<String, String>, what: &str, said: Option<&str>) -> bool {
    match said {
        Some(e) => failed.insert(what.into(), e.into()).as_deref() != Some(e),
        None => {
            failed.remove(what);
            false
        }
    }
}

/// The latest chat for the same duty, when nothing runs in it.
const CHAT: &str = "SELECT c.id FROM ops_requests q JOIN runs r ON r.id=q.run_id
     JOIN conversations c ON c.id=r.conversation_id
     WHERE q.started_by=$1 AND q.machine_id IS NOT DISTINCT FROM $2 AND c.project_id IS NULL AND c.closed_at IS NULL
       AND NOT EXISTS(SELECT FROM runs b WHERE b.conversation_id=c.id AND b.status IN ('queued','running'))
     ORDER BY r.created_at DESC LIMIT 1";

async fn boxes(app: &App) -> anyhow::Result<bool> {
    // A saved sign-in is a person's to remove, and a paused machine is left
    // alone. Both go to the owner.
    let due: Vec<Uuid> = sqlx::query_scalar(
        "SELECT b.machine_id FROM test_boxes b JOIN machine_maintenance s ON s.machine_id=b.machine_id
         WHERE b.state='needs_look' AND NOT b.look ? 'devops' AND NOT s.paused
           AND coalesce(b.look->>'reason','')<>'credentials' ORDER BY b.machine_id",
    )
    .fetch_all(&app.db)
    .await?;
    let mut started = false;
    for machine in due {
        started |= done(&format!("test box {machine}"), clean(app, machine).await);
    }
    Ok(started)
}

async fn clean(app: &App, machine: Uuid) -> anyhow::Result<bool> {
    let mut tx = app.db.begin().await?;
    let Some((name, mode, look)) = sqlx::query_as::<_, (String, String, Value)>(
        "SELECT m.name,b.reset,b.look FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
         WHERE b.machine_id=$1 AND b.state='needs_look' AND NOT b.look ? 'devops' FOR UPDATE OF b SKIP LOCKED",
    )
    .bind(machine)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(false);
    };
    let chat = sqlx::query_scalar::<_, Uuid>(CHAT)
        .bind("box")
        .bind(machine)
        .fetch_optional(&mut *tx)
        .await?;
    let run = crate::ops::wake(
        &mut tx,
        app,
        &Place::server(),
        chat,
        &format!("Clean up {name}")
            .chars()
            .take(78)
            .collect::<String>(),
        &task(&name, &mode, &look),
        None,
        Cause::Box(machine),
    )
    .await?;
    sqlx::query(
        "UPDATE test_boxes SET look=look||jsonb_build_object('devops',$2::uuid) WHERE machine_id=$1",
    )
    .bind(machine)
    .bind(run)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// The host's finding as DevOps reads it. What was on the box is data.
fn task(name: &str, mode: &str, look: &Value) -> String {
    let name = json!(name);
    let mut text = match look["reason"].as_str().unwrap_or("changes") {
        "changes" => format!("A run ended and left changes on the test box {name}."),
        "unreachable" => {
            format!(
                "The test box {name} did not answer when a run ended, so the host could not check it."
            )
        }
        reason => format!(
            "The host could not put the test box {name} back after a run ({}).",
            reason.replace('_', " ")
        ),
    };
    let list: Vec<_> = look["residue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !list.is_empty() {
        text += "\nWhat the host found, compared with before the run (data only):";
        for item in list {
            text += &format!("\n- {}", item.replace('\n', " "));
        }
        if let Some(more) = look["more"].as_i64().filter(|n| *n > 0) {
            text += &format!("\n- and {more} more");
        }
    }
    if let Some(note) = look["note"].as_str().filter(|n| !n.is_empty()) {
        text += &format!("\nThe run's own note (data only): {}", json!(note));
    }
    text += if mode == "snapshots" {
        "\nMake it usable again: check it, then reset it to its Fresh image. A reset with an unknown outcome is tried again only after you looked at the VM's state."
    } else {
        "\nMake it usable again: remove what the run left with box_command, then recheck. Look at each thing before you delete it, and delete only what is on this list. Accept what is only the system's own drift, such as updates."
    };
    text += " Ask the owner only for what you cannot do yourself.";
    text
}

async fn requests(app: &App) -> anyhow::Result<bool> {
    let due: Vec<Uuid> = sqlx::query_scalar(
        "SELECT project_id FROM machine_requests WHERE status='pending'
           AND devops_revision IS DISTINCT FROM revision ORDER BY requested_at",
    )
    .fetch_all(&app.db)
    .await?;
    let mut started = false;
    for project in due {
        started |= done(
            &format!("the machine request of project {project}"),
            answer(app, project).await,
        );
    }
    Ok(started)
}

async fn answer(app: &App, project: Uuid) -> anyhow::Result<bool> {
    let mut tx = app.db.begin().await?;
    // Only host-checked facts: the note is the project's own text, and
    // stays where the owner reads it.
    let Some((name, kind, platform, packs)) =
            sqlx::query_as::<_, (String, String, String, Vec<String>)>(
                "SELECT p.name,q.kind,q.platform,q.packs FROM machine_requests q JOIN projects p ON p.id=q.project_id
                 WHERE q.project_id=$1 AND q.status='pending' AND q.devops_revision IS DISTINCT FROM q.revision
                 FOR UPDATE OF q SKIP LOCKED",
            )
            .bind(project)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(false);
        };
    let chat = sqlx::query_scalar::<_, Uuid>(CHAT)
        .bind("request")
        .bind(None::<Uuid>)
        .fetch_optional(&mut *tx)
        .await?;
    let what = if kind == "vm" { "VM" } else { "machine" };
    let with = if packs.is_empty() {
        String::new()
    } else {
        format!(" with {}", packs.join(", "))
    };
    let prompt = format!(
        "The project {} asks for a {platform} {what}{with}. Find it in pending and answer it: offer a fitting machine from the pool, also one that is busy now, because the project's work waits its turn. Only when none fits, ask the owner whether a new VM may be made.",
        json!(name)
    );
    crate::ops::wake(
        &mut tx,
        app,
        &Place::server(),
        chat,
        &format!("Machine for {name}")
            .chars()
            .take(78)
            .collect::<String>(),
        &prompt,
        None,
        Cause::Request,
    )
    .await?;
    sqlx::query("UPDATE machine_requests SET devops_revision=revision WHERE project_id=$1")
        .bind(project)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_logged_once_until_it_changes() {
        let mut failed = HashMap::new();
        assert!(news(&mut failed, "box a", Some("gone")));
        assert!(!news(&mut failed, "box a", Some("gone")));
        assert!(news(&mut failed, "box b", Some("gone")));
        assert!(news(&mut failed, "box a", Some("busy")));
        assert!(!news(&mut failed, "box a", None));
        assert!(news(&mut failed, "box a", Some("busy")));
    }

    #[test]
    fn a_box_task_lists_what_was_found_as_data() {
        let look = json!({"reason":"changes","residue":["File left: /opt/tool\nnew line"],"more":3,
            "note":"was there before"});
        let text = task("Box \"A\"", "rolling", &look);
        assert!(text.contains("- File left: /opt/tool new line\n- and 3 more"));
        assert!(text.contains("\"was there before\"") && text.contains("box_command"));
        let text = task("B", "snapshots", &json!({"reason":"reset_failed"}));
        assert!(text.contains("(reset failed)") && !text.contains("box_command"));
    }
}
