//! The connection to a machine for checks, approved by the owner with one
//! tap. DevOps proposes a tagged device and its dedicated account; the host
//! reads the host key itself over the tailnet. What the owner sees is what is
//! approved: the route takes only the server owner and only the fingerprint
//! they were shown, and the host checks tag and host key again before it
//! writes the private entry its SSH client reads
//! (src/runner/dev/enroll/approved.rs). A row here gives access to nothing.
use super::{Actor, Tx};
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, conflict, denied,
    ops::{Cause, Place},
    runner::{
        boxes as tailnet,
        dev::{
            approved::{self, Entry},
            trusted_targets,
        },
    },
};
use axum::{
    Json, Router,
    extract::{Extension, Path, State},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/trust", get(list))
        .route("/api/trust/{id}", post(decide))
}

const GONE: &str = "This request changed. Refresh and look again.";
const SILENT: &str =
    "The machine did not show an SSH host key. Turn on SSH or Tailscale SSH there, then try again.";

fn owner(login: &str) -> Api<()> {
    if login != LOCAL {
        return Err(denied());
    }
    Ok(())
}

async fn list(State(app): State<App>, Extension(Operator(login)): Actor) -> Api {
    owner(&login)?;
    let devices: Value = sqlx::query_scalar(
        "SELECT coalesce(jsonb_agg(jsonb_build_object('id',id,'name',name,'platform',platform,'address',address,
            'account',account,'fingerprint',fingerprint,'state',state,'created_at',created_at)
            ORDER BY state='pending' DESC,created_at DESC),'[]')
         FROM trusted_devices WHERE state IN ('pending','approved')",
    )
    .fetch_one(&app.db)
    .await?;
    Ok(Json(json!({ "devices": devices })))
}

/// Machines that wait for the owner's tap, by name.
pub(super) async fn pending(tx: &mut Tx<'_>) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar("SELECT name FROM trusted_devices WHERE state='pending' ORDER BY created_at")
        .fetch_all(&mut **tx)
        .await
}

/// How many wait, for the attention bell.
pub(crate) async fn waiting(app: &App) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM trusted_devices WHERE state='pending'")
        .fetch_one(&app.db)
        .await
}

/// The device's own tailnet IP, so that no name server decides where the
/// host key is read. It must be tagged for tests, not production, and online.
async fn reach(address: &str) -> Api<String> {
    let status = tailnet::status()
        .await
        .map_err(|_| conflict("Check Tailscale on the server."))?;
    if !tailnet::tagged(&status, address).map_err(conflict)? {
        return Err(conflict("The machine is offline. Start it and try again."));
    }
    let ip = status["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|peers| peers.values())
        .find(|p| {
            [&p["DNSName"], &p["HostName"]].iter().any(|n| {
                n.as_str()
                    .is_some_and(|n| n.trim_end_matches('.').eq_ignore_ascii_case(address))
            })
        })
        .and_then(|p| p["TailscaleIPs"][0].as_str())
        .unwrap_or(address);
    Ok(ip.to_owned())
}

/// A device DevOps proposes, already read by the host.
pub(super) struct Proposal {
    name: String,
    platform: String,
    address: String,
    account: String,
    host_key: String,
    fingerprint: String,
}

impl Proposal {
    fn entry(&self) -> Entry<'_> {
        Entry {
            name: &self.name,
            platform: &self.platform,
            address: &self.address,
            account: &self.account,
            host_key: &self.host_key,
        }
    }

    pub(super) async fn read(
        app: &App,
        (name, platform, address): (&str, &str, &str),
        account: &str,
    ) -> Api<Self> {
        let trusted = trusted_targets(&app.cfg.state).map_err(|e| conflict(&e.to_string()))?;
        if trusted
            .iter()
            .any(|t| t.address.eq_ignore_ascii_case(address))
        {
            return Err(conflict("The owner already approved this machine."));
        }
        // A machine the owner connected by hand keeps that connection.
        let by_hand: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM dev_machines WHERE kind='tailscale' AND lower(address)=lower($1)
             AND runner NOT IN ('',$2))",
        )
        .bind(address)
        .bind(approved::alias(address))
        .fetch_one(&app.db)
        .await?;
        if by_hand {
            return Err(conflict(
                "The owner set up this machine's connection by hand. Check the machine instead.",
            ));
        }
        let at = reach(address).await?;
        let host_key = approved::scan(&at).await.map_err(|e| {
            eprintln!("Could not read a machine's host key: {e:#}");
            conflict(SILENT)
        })?;
        let fingerprint = approved::fingerprint(&host_key).ok_or_else(|| conflict(SILENT))?;
        approved::public_key(&app.cfg.state).await.map_err(|e| {
            eprintln!("Could not prepare the server's key for machines: {e:#}");
            conflict("The server could not prepare its key. The server log has the reason.")
        })?;
        let proposal = Self {
            name: name.to_owned(),
            platform: platform.to_owned(),
            address: address.to_owned(),
            account: account.trim().to_owned(),
            host_key,
            fingerprint,
        };
        if !approved::valid(&app.cfg.state, &proposal.entry()) {
            return Err(bad(
                "Enter the bench username using letters, digits, dots, dashes or underscores. The names root, Administrator and 0 are reserved.",
            ));
        }
        Ok(proposal)
    }

    /// Ask the owner. A new proposal for the same machine replaces the one
    /// that still waits.
    pub(super) async fn save(&self, tx: &mut Tx<'_>, run: Uuid) -> sqlx::Result<()> {
        sqlx::query(
            "UPDATE trusted_devices SET state='declined',decided_at=now()
             WHERE lower(address)=lower($1) AND state='pending'",
        )
        .bind(&self.address)
        .execute(&mut **tx)
        .await?;
        // Approved once, and its entry is gone from the server since.
        sqlx::query(
            "UPDATE trusted_devices SET state='removed' WHERE lower(address)=lower($1) AND state='approved'",
        )
        .bind(&self.address)
        .execute(&mut **tx)
        .await?;
        sqlx::query(
            "INSERT INTO trusted_devices(name,platform,address,account,host_key,fingerprint,run_id)
             VALUES($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(&self.name)
        .bind(&self.platform)
        .bind(&self.address)
        .bind(&self.account)
        .bind(&self.host_key)
        .bind(&self.fingerprint)
        .bind(run)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    pub(super) fn receipt(&self) -> String {
        format!(
            "Asked the owner to approve the connection to {} as {} (host key {}). It waits for their tap here in DevOps; go on once they approved.",
            json!(self.name),
            self.account,
            self.fingerprint
        )
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Decision {
    /// `fingerprint` is the one on the owner's screen.
    Approve {
        fingerprint: String,
    },
    Decline {},
    /// Take an approved connection back.
    Remove {},
}

#[derive(sqlx::FromRow)]
struct Row {
    name: String,
    platform: String,
    address: String,
    account: String,
    host_key: String,
    fingerprint: String,
    run_id: Option<Uuid>,
}

async fn decide(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(decision): Json<Decision>,
) -> Api {
    owner(&login)?;
    match decision {
        Decision::Approve { fingerprint } => approve(&app, id, &fingerprint).await?,
        Decision::Decline {} => settle(&app, id, "pending", "declined").await?,
        Decision::Remove {} => {
            settle(&app, id, "approved", "removed").await?;
        }
    }
    app.private_changed(LOCAL);
    app.changed();
    Ok(Json(json!({"ok":true})))
}

async fn settle(app: &App, id: Uuid, from: &str, to: &str) -> Api<()> {
    let mut tx = app.db.begin().await?;
    sqlx::query("UPDATE trusted_devices SET state=$3,decided_at=now() WHERE id=$1 AND state=$2 RETURNING id")
        .bind(id)
        .bind(from)
        .bind(to)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict(GONE))?;
    // Declined too: an approval the server did not finish can have left one.
    approved::remove(&app.cfg.state, id).map_err(|e| {
        eprintln!("Could not remove a machine's connection: {e:#}");
        conflict("The server could not remove it. The server log has the reason.")
    })?;
    tx.commit().await?;
    Ok(())
}

async fn approve(app: &App, id: Uuid, shown: &str) -> Api<()> {
    let mut tx = app.db.begin().await?;
    let row = sqlx::query_as::<_, Row>(
        "SELECT name,platform,address,account,host_key,fingerprint,run_id FROM trusted_devices
         WHERE id=$1 AND state='pending' AND fingerprint=$2 FOR UPDATE",
    )
    .bind(id)
    .bind(shown)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| conflict(GONE))?;
    // Between the proposal and the tap the tag or the machine can change.
    let at = reach(&row.address).await?;
    let now = approved::scan(&at).await.map_err(|_| conflict(SILENT))?;
    if now != row.host_key {
        return Err(conflict(
            "The machine shows another host key now. Decline this and ask DevOps to propose it again.",
        ));
    }
    let proposal = Proposal {
        name: row.name,
        platform: row.platform,
        address: row.address,
        account: row.account,
        host_key: row.host_key,
        fingerprint: row.fingerprint,
    };
    sqlx::query("UPDATE trusted_devices SET state='approved',decided_at=now() WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    // Added before as a plain device: it is the same machine.
    sqlx::query(
        "UPDATE dev_machines SET runner=$2,revision=revision+1,observation=NULL,checked_at=NULL
         WHERE kind='tailscale' AND lower(address)=lower($1) AND runner=''",
    )
    .bind(&proposal.address)
    .bind(approved::alias(&proposal.address))
    .execute(&mut *tx)
    .await?;
    // The chat that proposed it goes on by itself.
    let chat = sqlx::query_as::<_, (Uuid, String, bool)>(
        "SELECT c.id,q.started_by,EXISTS(SELECT FROM runs b WHERE b.conversation_id=c.id AND b.status IN ('queued','running'))
         FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN ops_requests q ON q.run_id=r.id
         WHERE r.id=$1 AND c.closed_at IS NULL",
    )
    .bind(row.run_id)
    .fetch_optional(&mut *tx)
    .await?;
    let title = format!("Set up {}", proposal.name);
    let prompt = format!(
        "I approved the connection to {}. Enroll it, check it, and go on with what it was for.",
        json!(proposal.name)
    );
    let (conversation, cause) = match chat {
        Some((id, by, false)) => (
            Some(id),
            if by == "owner" {
                Cause::Owner
            } else {
                Cause::Message
            },
        ),
        _ => (None, Cause::Message),
    };
    crate::ops::wake(
        &mut tx,
        app,
        &Place::server(),
        conversation,
        &title.chars().take(78).collect::<String>(),
        &prompt,
        None,
        cause,
    )
    .await
    .map_err(|e| {
        eprintln!("Could not start DevOps after an approval: {e:#}");
        conflict("The server could not go on. Try again.")
    })?;
    approved::approve(&app.cfg.state, id, &proposal.entry()).map_err(|e| {
        eprintln!("Could not write a machine's connection: {e:#}");
        conflict("The server could not save the connection. The server log has the reason.")
    })?;
    if let Err(e) = tx.commit().await {
        let _ = approved::remove(&app.cfg.state, id);
        return Err(e.into());
    }
    crate::scheduler::wake();
    Ok(())
}
