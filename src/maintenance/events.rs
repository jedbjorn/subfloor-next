//! Passive imports from an existing relay. Every accepted hint is consumed
//! before networking. No raw fields or external errors enter a receipt.
mod policy;

use super::{
    Actor, Api, App, Connection, DbJson, Extension, Finding, Json, LOCAL, LocalConnection, Project,
    State, Task, Tx, Uuid, bad, denied,
    event_input::{self, Event, Kind},
    intake, json, owner, pr, runner, stale,
};
use crate::github::dependabot::{Expected, Scan};
use axum::{body::to_bytes, extract::Request};
use sha2::{Digest, Sha256};
use sqlx::Acquire;

pub(super) use policy::change;
pub(crate) use policy::{current, pairing_changed, recover};

#[derive(sqlx::FromRow)]
struct Authorization {
    revision: Uuid,
    action: String,
    fresh: bool,
}

struct Receipt {
    id: Uuid,
    revision: Uuid,
    paid: bool,
}

enum Outcome {
    Held(&'static str),
    Synced,
    Queued(Uuid),
}

impl Receipt {
    async fn save(&self, tx: &mut Tx<'_>, outcome: Outcome) -> Api {
        let (status, reason, run) = match outcome {
            Outcome::Held(reason) => ("held", reason, None),
            Outcome::Synced => ("synced", "Updated tracking without starting a Build.", None),
            Outcome::Queued(run) => (
                "queued",
                "Sent the matching item for a reviewed Build.",
                Some(run),
            ),
        };
        sqlx::query(
            "UPDATE maintenance_events SET status=$2,reason=$3,run_id=$4,
            started_on=CASE WHEN $4::uuid IS NOT NULL THEN (clock_timestamp() AT TIME ZONE 'UTC')::date END
            WHERE id=$1 AND ($4::uuid IS NULL OR maintenance_event_fresh(updated_at)) RETURNING id",
        )
        .bind(self.id)
        .bind(status)
        .bind(reason)
        .bind(run)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(stale)?;
        Ok(Json(json!({"status":status,"reason":reason})))
    }
}

impl Event {
    async fn authorize(&self, tx: &mut Tx<'_>, p: &Project, pin: &[u8]) -> Api<Authorization> {
        if !p.repository.eq_ignore_ascii_case(&self.repository) {
            return Err(denied());
        }
        sqlx::query_as(
            "SELECT event_revision AS revision,event_action AS action,
                $5::text::timestamptz>event_enabled AND maintenance_event_fresh($5::text::timestamptz) AS fresh
            FROM maintenance_projects WHERE project_id=$1 AND event_repository=$2 AND event_installation=$3
                AND event_pin=$4 AND event_action<>'off' AND mode<>'off'",
        )
        .bind(p.id)
        .bind(self.repository_id)
        .bind(self.installation_id)
        .bind(pin)
        .bind(&self.updated_at)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(denied)
    }

    async fn claim(
        &self,
        tx: &mut Tx<'_>,
        project: Uuid,
        auth: &Authorization,
    ) -> Api<Option<Receipt>> {
        // A delivery collision consumes the new body too. A changed header
        // on a previously seen body cannot accrue extra rows.
        let delivery = Sha256::digest(self.delivery.as_bytes());
        for digest in [self.digest.as_slice(), delivery.as_slice()] {
            if sqlx::query("INSERT INTO maintenance_event_keys VALUES($1) ON CONFLICT DO NOTHING")
                .bind(digest)
                .execute(&mut **tx)
                .await?
                .rows_affected()
                == 0
            {
                return Ok(None);
            }
        }
        let source = match self.kind {
            Kind::Alert => "alert",
            Kind::Pull { .. } => "pr",
        };
        let id = sqlx::query_scalar(
            "INSERT INTO maintenance_events(project_id,revision,repository_id,source,number,updated_at)
            VALUES($1,$2,$3,$4,$5,$6::text::timestamptz) ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(project)
        .bind(auth.revision)
        .bind(self.repository_id)
        .bind(source)
        .bind(self.number)
        .bind(&self.updated_at)
        .fetch_optional(&mut **tx)
        .await?;
        Ok(id.map(|id| Receipt {
            id,
            revision: auth.revision,
            paid: matches!(
                (auth.action.as_str(), source),
                ("prepare", "alert") | ("verify_pr", "pr") | ("prepare_and_verify", _)
            ),
        }))
    }

    fn expected(&self, revision: Uuid) -> Expected<'_> {
        let pull = match &self.kind {
            Kind::Alert => None,
            Kind::Pull { id, head } => Some((*id, head.as_str())),
        };
        Expected {
            revision,
            repository: self.repository_id,
            number: self.number,
            updated_at: &self.updated_at,
            pull,
        }
    }

    // Nothing from the signed body supplies a path, command or model input.
    // All reads finish before the project and common admission locks resume.
    async fn candidate(
        &self,
        app: &App,
        p: &Project,
        receipt: &Receipt,
        scan: &Scan,
    ) -> Result<Task, &'static str> {
        let pulls = scan
            .pulls
            .as_deref()
            .ok_or("Sync GitHub and check the PR list.")?;
        match self.kind {
            Kind::Alert => {
                let pulls = scan.covering(self.number);
                if !pulls.is_empty() {
                    return Err(
                        "An open Dependabot PR may already update this package. Check that PR first.",
                    );
                }
                let base = runner::validate_repo(p.path.as_ref())
                    .await
                    .map_err(|_| "Check the registered checkout and committed HEAD.")?;
                Ok(Task::Alert { base, pulls })
            }
            Kind::Pull { .. } => {
                p.require_local()
                    .map_err(|_| "Select the local Linux dev target to verify PRs.")?;
                let facts = pulls
                    .iter()
                    .find(|f| f.number == self.number)
                    .ok_or("Sync GitHub and check the PR identity.")?;
                let expected = self.expected(receipt.revision);
                let verified = pr::acquire(
                    &p.repository(app),
                    &p.path,
                    p.required_ci,
                    facts,
                    Some(&expected),
                )
                .await?;
                Ok(Task::Verify(Box::new(verified.source)))
            }
        }
    }
}

pub(super) async fn import(
    State(app): State<App>,
    actor: Actor,
    connection: Connection,
    request: Request,
) -> Api {
    let Extension(LocalConnection(local)) = connection;
    owner(actor)?;
    if !local {
        return Err(denied());
    }
    let headers = request.headers();
    if request.uri().query().is_some()
        || headers.get("x-sf-import").is_none_or(|v| v != "1")
        || headers.keys().any(|k| {
            k == "origin"
                || k.as_str().starts_with("sec-fetch-")
                || k.as_str().starts_with("x-forwarded-")
                || k == "x-real-ip"
        })
    {
        return Err(denied());
    }
    let rejected = || bad("Could not verify a supported GitHub delivery.");
    let bytes = to_bytes(request.into_body(), event_input::MAX_ENVELOPE)
        .await
        .map_err(|_| rejected())?;
    let profile = event_input::profile(&app).map_err(|_| rejected())?;
    let Some(event) = profile.verify(&bytes) else {
        let hint = profile.hint(&bytes).ok_or_else(rejected)?;
        return hinted(&app, hint).await?.ok_or_else(rejected);
    };
    let mut tx = app.db.begin().await?;
    let id =
        sqlx::query_scalar("SELECT project_id FROM maintenance_projects WHERE event_repository=$1")
            .bind(event.repository_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(denied)?;
    let p = Project::lock(&mut tx, id, LOCAL).await?;
    let auth = event.authorize(&mut tx, &p, &profile.pin).await?;
    if crate::github::credential::waiting(&mut *tx)
        .await?
        .contains(&id)
    {
        return Err(crate::ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "The vault is closed. Send the delivery again after the vault is opened, or use Sync in Maintenance if it is older than ten minutes.".into(),
        ));
    }
    let Some(receipt) = event.claim(&mut tx, id, &auth).await? else {
        tx.commit().await?;
        return Ok(Json(
            json!({"status":"duplicate","reason":"Already received."}),
        ));
    };
    if !auth.fresh {
        let response = receipt
            .save(
                &mut tx,
                Outcome::Held("Outside the active time window. Sync GitHub to reconcile."),
            )
            .await?;
        tx.commit().await?;
        app.private_changed(LOCAL);
        return Ok(response);
    }
    intake::start(&mut tx, &p).await?;
    tx.commit().await?;
    app.private_changed(LOCAL);

    let scan = intake::scan(
        &app,
        p.id,
        &p.repository,
        p.github_revision,
        Some(event.expected(receipt.revision)),
    )
    .await;
    let candidate = if let Ok(scan) = &scan
        && receipt.paid
        && scan.matched
    {
        Some(event.candidate(&app, &p, &receipt, scan).await)
    } else {
        None
    };
    let mut tx = app.db.begin().await?;
    let now = Project::lock(&mut tx, id, LOCAL).await?;
    let auth = event.authorize(&mut tx, &now, &profile.pin).await?;
    if auth.revision != receipt.revision || !current(&app, &profile.pin) {
        return Err(stale());
    }
    let outcome = if now.revision != p.revision + 1 || !auth.fresh {
        Outcome::Held("A newer sync started or the event expired. Check the latest items.")
    } else if let Ok(scan) = &scan {
        scan.save(&mut tx, &now).await?;
        receipt
            .evaluate(&app, &mut tx, &now, scan, &event, candidate)
            .await?
    } else {
        Outcome::Held("Could not confirm the repository. Check GitHub access and sync again.")
    };
    let queued = matches!(outcome, Outcome::Queued(_));
    let response = receipt.save(&mut tx, outcome).await?;
    tx.commit().await?;
    if queued {
        app.changed()
    } else {
        app.private_changed(LOCAL)
    }
    Ok(response)
}

/// A check, status or pull request delivery for a pull request the host
/// watches: read it now. It sets no state. One that names no watched pull
/// request is refused like any unsupported delivery, and consumes nothing.
async fn hinted(app: &App, hint: event_input::Hint) -> Api<Option<Json<serde_json::Value>>> {
    let mut tx = app.db.begin().await?;
    let matched =
        crate::github::watch::hint(&mut tx, &hint.repository, &hint.numbers, &hint.heads).await?;
    if matched == 0 {
        return Ok(None);
    }
    let delivery = Sha256::digest(hint.delivery.as_bytes());
    for digest in [hint.digest.as_slice(), delivery.as_slice()] {
        if sqlx::query("INSERT INTO maintenance_event_keys VALUES($1) ON CONFLICT DO NOTHING")
            .bind(digest)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            == 0
        {
            // Dropping the transaction undoes the read request too.
            return Ok(Some(Json(
                json!({"status":"duplicate","reason":"Already received."}),
            )));
        }
    }
    tx.commit().await?;
    crate::github::watch::wake();
    Ok(Some(Json(
        json!({"status":"checking","reason":"Checking the pull request now."}),
    )))
}

impl Receipt {
    async fn evaluate(
        &self,
        app: &App,
        tx: &mut Tx<'_>,
        p: &Project,
        scan: &Scan,
        event: &Event,
        candidate: Option<Result<Task, &'static str>>,
    ) -> Api<Outcome> {
        if scan.pulls.is_none()
            || (scan.alerts.is_none() && !(self.paid && matches!(event.kind, Kind::Pull { .. })))
        {
            return Ok(Outcome::Held(
                "Incomplete GitHub coverage. Check permissions and sync again.",
            ));
        }
        if !scan.matched {
            return Ok(Outcome::Held(
                "The exact open item and update time could not be confirmed.",
            ));
        }
        // The scan confirmed this exact event. Capture only
        // its typed package name, never a later sync or a PR's prose.
        sqlx::query(
            "INSERT INTO maintenance_event_labels
             SELECT e.id,i.facts->>'package',i.facts->>'ecosystem'
             FROM maintenance_events e JOIN maintenance_items i
                ON i.project_id=e.project_id AND i.source=e.source AND i.number=e.number
             WHERE e.id=$1 AND e.source='alert' AND i.repository=lower($2) AND i.open",
        )
        .bind(self.id)
        .bind(&p.repository)
        .execute(&mut **tx)
        .await?;
        let task = match candidate {
            None => return Ok(Outcome::Synced),
            Some(Ok(task)) => task,
            Some(Err(reason)) => return Ok(Outcome::Held(reason)),
        };
        if let Task::Verify(pr) = &task {
            sqlx::query("INSERT INTO maintenance_event_labels VALUES($1,$2,$3)")
                .bind(self.id)
                .bind(&pr.package)
                .bind(&pr.ecosystem)
                .execute(&mut **tx)
                .await?;
        }
        // Never retry the same PR revision, including after an opt-out,
        // repository rename or new delivery ID.
        let target=sqlx::query_as::<_,(Uuid,DbJson<Finding>)>(
            "SELECT i.id,i.facts FROM maintenance_status i
             JOIN maintenance_events v ON v.project_id=i.project_id AND v.number=i.number AND v.source=i.source
             WHERE i.project_id=$1 AND i.repository=lower($2) AND v.id=$3 AND i.open
               AND ((i.source='alert' AND i.state='open' AND i.facts->>'version' IS NOT NULL)
                 OR (i.source='pr' AND i.hold IS NULL AND NOT EXISTS (
                    SELECT FROM maintenance_attempts a WHERE a.project_id=i.project_id
                        AND a.facts->'repository_id'=i.facts->'repository_id'
                        AND a.facts->'pull_id'=i.facts->'pull_id'
                        AND a.facts->'base'=i.facts->'base' AND a.facts->'head'=i.facts->'head')))")
            .bind(p.id).bind(&p.repository).bind(self.id).fetch_optional(&mut **tx).await?;
        let Some((id, facts)) = target else {
            return Ok(Outcome::Held(match event.kind {
                Kind::Alert => {
                    "Already attempted or no available patch. Review this alert manually."
                }
                Kind::Pull { .. } => {
                    "This PR was held or already attempted. Check the original review or verify manually."
                }
            }));
        };
        p.require_build(&p.mode)?;
        let mut admission = tx.begin().await?;
        // Never use the caller's delivery ID as a manual authorization.
        sqlx::query(
            "INSERT INTO maintenance_requests(project_id,request_id,operation)
            VALUES($1,$2,jsonb_build_object('operation','event','item',$3::uuid))",
        )
        .bind(p.id)
        .bind(self.id)
        .bind(id)
        .execute(&mut *admission)
        .await?;
        match p
            .enqueue(app, &mut admission, self.id, (id, facts.0), task)
            .await
        {
            Ok(run) => {
                admission.commit().await?;
                Ok(Outcome::Queued(run))
            }
            Err(_) => {
                admission.rollback().await?;
                Ok(Outcome::Held(
                    "Could not start a Build. Check active maintenance and dev availability.",
                ))
            }
        }
    }
}
