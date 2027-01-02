//! A project admin can ask for one additional dev target. An owner offer
//! creates an inactive project environment with the requested requirements.
use super::{Actor, Tx, attach, lock_admin, settings::configure_packs, validate_request};
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

// Both ADM modes can match the recorded offer to a current assignment.
// Keep free text, identities and detached machine details out of prompts.
#[derive(sqlx::FromRow, Default)]
pub(super) struct Summary {
    pub revision: i64,
    pub data: serde_json::Value,
    pub offered: Option<Uuid>,
}

pub(super) async fn summary(tx: &mut Tx<'_>, pid: Uuid, login: &str) -> sqlx::Result<Summary> {
    Ok(sqlx::query_as(
        "SELECT q.revision,e.machine_id AS offered,
            jsonb_build_object('status',q.status,'kind',q.kind,'platform',q.platform,'packs',q.packs,
                'offer_attached',e.machine_id IS NOT NULL) AS data
         FROM machine_requests q JOIN members m ON m.project_id=q.project_id
         LEFT JOIN dev_environments e ON e.project_id=q.project_id AND e.machine_id=q.machine_id
         WHERE q.project_id=$1 AND m.login=$2 AND m.role='admin'",
    )
    .bind(pid)
    .bind(login)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or_default())
}

#[derive(Deserialize)]
pub(super) struct Edit {
    revision: i64,
    #[serde(default)]
    note: String,
    #[serde(flatten)]
    action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Action {
    Request {
        kind: String,
        platform: String,
        packs: Vec<String>,
    },
    Cancel {},
    Offer {
        id: Uuid,
        machine_revision: i64,
        pause_revision: i64,
    },
    Block {},
}

pub(super) async fn edit(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(pid): Path<Uuid>,
    Json(edit): Json<Edit>,
) -> Api {
    if matches!(edit.action, Action::Offer { .. } | Action::Block {}) && login != LOCAL {
        return Err(denied());
    }
    let mut tx = app.db.begin().await?;
    // This serializes first requests, edits, attachment and roster changes.
    lock_admin(&mut tx, pid, &login).await?;
    let admins = apply(&mut tx, pid, &login, edit.revision, edit.action, &edit.note).await?;
    tx.commit().await?;
    for admin in admins {
        app.private_changed_in(
            &admin,
            crate::changes::What::project(pid).on(crate::changes::About::Machines),
        );
    }
    Ok(Json(json!({"ok":true})))
}

// The caller holds lock_admin and commits the request with its own receipt.
pub(super) async fn apply(
    tx: &mut Tx<'_>,
    pid: Uuid,
    login: &str,
    expected: i64,
    action: Action,
    note: &str,
) -> Api<Vec<String>> {
    if matches!(action, Action::Offer { .. } | Action::Block {}) && login != LOCAL {
        return Err(denied());
    }
    let (revision, pending) = sqlx::query_as::<_, (i64, bool)>(
        "SELECT revision,status='pending' FROM machine_requests WHERE project_id=$1 FOR UPDATE",
    )
    .bind(pid)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or_default();
    if revision != expected || (!pending && !matches!(action, Action::Request { .. })) {
        return Err(conflict(
            "The machine request changed. Refresh before continuing.",
        ));
    }
    validate_note(note)?;
    let note = note.trim();
    match action {
        Action::Request {
            kind,
            platform,
            mut packs,
        } => {
            validate_request(&kind, &platform)?;
            configure_packs(&mut packs, &[], &platform)?;
            sqlx::query(
                "INSERT INTO machine_requests(project_id,requester,kind,platform,packs,note,status,requested_at)
                 VALUES($1,$2,$3,$4,$5,$6,'pending',statement_timestamp())
                 ON CONFLICT(project_id) DO UPDATE SET revision=machine_requests.revision+1,
                 requester=$2,kind=$3,platform=$4,packs=$5,note=$6,status='pending',
                 requested_at=excluded.requested_at,machine_id=NULL,answer='',answered_at=NULL"
            )
            .bind(pid)
            .bind(login)
            .bind(kind)
            .bind(platform)
            .bind(packs)
            .bind(note)
            .execute(&mut **tx)
            .await?;
        }
        Action::Cancel {} => {
            sqlx::query("SELECT cancel_machine_request($1)")
                .bind(pid)
                .execute(&mut **tx)
                .await?;
        }
        Action::Block {} => {
            if note.is_empty() {
                return Err(bad(
                    "Explain what is needed before a machine can be offered.",
                ));
            }
            answer(tx, pid, None, note).await?;
        }
        Action::Offer {
            id,
            machine_revision,
            pause_revision,
        } => {
            offer(tx, pid, id, machine_revision, pause_revision).await?;
            answer(tx, pid, Some(id), note).await?;
        }
    }
    let admins = sqlx::query_scalar::<_, String>(
        "SELECT login FROM members WHERE project_id=$1 AND role='admin'",
    )
    .bind(pid)
    .fetch_all(&mut **tx)
    .await?;
    Ok(admins)
}

async fn offer(tx: &mut Tx<'_>, pid: Uuid, id: Uuid, revision: i64, pause: i64) -> Api<()> {
    // Pin the registration and maintenance state the owner reviewed. Other
    // projects' assignments may change at any time. Sharing reserves no time.
    let packs = sqlx::query_scalar::<_, Vec<String>>(
        "SELECT r.packs FROM machine_requests r
         JOIN dev_machines m ON m.kind<>'local' AND m.platform=r.platform
         JOIN machine_maintenance s ON s.machine_id=m.id
         WHERE r.project_id=$1 AND m.id=$2 AND m.revision=$3 AND s.pause_revision=$4
         AND NOT EXISTS (SELECT FROM pooled_machines WHERE id=$2)
         AND NOT EXISTS (SELECT FROM dev_environments e WHERE e.project_id=$1 AND e.machine_id=$2)
         FOR SHARE OF m,s",
    )
    .bind(pid)
    .bind(id)
    .bind(revision)
    .bind(pause)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("Review the matching machines and maintenance state again."))?;
    if !attach(tx, pid, id, &packs).await? {
        return Err(conflict("This project already has that environment."));
    }
    Ok(())
}

async fn answer(tx: &mut Tx<'_>, pid: Uuid, machine: Option<Uuid>, note: &str) -> Api<()> {
    sqlx::query(
        "UPDATE machine_requests SET revision=revision+1,requester=NULL,
         status=CASE WHEN $2::uuid IS NULL THEN 'blocked' ELSE 'offered' END,
         machine_id=$2,answer=$3,answered_at=statement_timestamp() WHERE project_id=$1",
    )
    .bind(pid)
    .bind(machine)
    .bind(note)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) fn validate_note(note: &str) -> Api<()> {
    if note.trim().chars().count() > 300 || note.chars().any(char::is_control) {
        return Err(bad("Use a single line of up to 300 characters."));
    }
    Ok(())
}
