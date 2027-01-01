//! A single private server-owner profile. Only an opaque opt-in is durable.
//! A publish can fail, time out or lose its receipt without affecting work.
use super::{Actor, Api, App, Json, Path, Project, State, Uuid, dashboard, owner};
use crate::{auth::LOCAL, bad, conflict, connections};
use axum::extract::rejection::JsonRejection;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::json;
use std::{path::PathBuf, time::Duration};
use tokio::sync::Semaphore;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    server: String,
    topic: String,
    token: String,
    host: String,
    owner: String,
    #[serde(skip)]
    pub(super) pin: Vec<u8>,
    /// The paired address the alert opens, with its Serve port.
    #[serde(skip)]
    address: String,
}

fn identifier(value: &str) -> bool {
    value
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

impl Profile {
    fn open(app: &App, path: PathBuf) -> Option<Self> {
        let pairing = app
            .cfg
            .tailnet_host
            .is_none()
            .then(|| app.cfg.state.join("serve.json"));
        let (mut p, pin) = super::private_file::read::<Self>(&path, pairing.as_deref())?;
        let url = reqwest::Url::parse(&p.server).ok()?;
        if url.scheme() != "https"
            || url.origin().ascii_serialization() != p.server
            || !(1..=64).contains(&p.topic.len())
            || !identifier(&p.topic)
            || !(16..=256).contains(&p.token.len())
            || !p.token.starts_with("tk_")
            || !identifier(&p.token)
            || !connections::valid_host(&p.host)
            || !connections::valid_login(&p.owner)
        {
            return None;
        }
        p.pin = pin;
        Some(p)
    }
}

pub(super) fn profile(app: &App) -> Result<Profile, &'static str> {
    let path = std::env::var_os("SF_NTFY_CONFIG").ok_or("unconfigured")?;
    let access = app.access();
    let address = access.address().ok_or("unpaired")?;
    let mut profile = Profile::open(app, path.into())
        .filter(|p| access.host.as_ref() == Some(&p.host) && p.owner == access.owner)
        .ok_or("invalid")?;
    profile.address = address;
    Ok(profile)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Setting {
    /// The last choice wins: a `revision` sent along is not compared.
    #[serde(default, rename = "revision")]
    _revision: IgnoredAny,
    enabled: bool,
}

pub(super) async fn change(
    State(app): State<App>,
    actor: Actor,
    Path(id): Path<Uuid>,
    request: Result<Json<Setting>, JsonRejection>,
) -> Api {
    owner(actor)?;
    let Json(setting) = request.map_err(|_| bad("Check the notification setting."))?;
    let mut tx = app.db.begin().await?;
    let p = Project::lock(&mut tx, id, LOCAL).await?;
    let stale = || conflict("Notification settings or access changed. Reload Maintenance.");
    if setting.enabled {
        // Alerts that go to another destination are turned off first: where
        // they go is what the owner agrees to.
        let pin = profile(&app).map_err(|_| stale())?.pin;
        sqlx::query(
            "UPDATE maintenance_projects SET notify_pin=$2,
                notify_revision=CASE WHEN notify_pin IS NULL THEN gen_random_uuid() ELSE notify_revision END
             WHERE project_id=$1 AND (notify_pin IS NULL OR notify_pin=$2)
               AND mode IN ('prepare','drive') AND login='local' RETURNING project_id",
        )
        .bind(p.id)
        .bind(pin)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(stale)?;
    } else {
        sqlx::query(
            "UPDATE maintenance_projects SET notify_pin=NULL,notify_revision=gen_random_uuid()
             WHERE project_id=$1 AND notify_pin IS NOT NULL",
        )
        .bind(p.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    app.private_changed(LOCAL);
    dashboard(&app, LOCAL).await
}

// A former owner or destination must never resume on a later re-pairing.
pub(crate) async fn recover(app: &App) -> sqlx::Result<()> {
    let pin = profile(app).ok().map(|p| p.pin);
    sqlx::query(
        "UPDATE maintenance_projects SET notify_pin=''::bytea
        WHERE octet_length(notify_pin)>0 AND notify_pin IS DISTINCT FROM $1",
    )
    .bind(&pin)
    .execute(&app.db)
    .await?;
    let Some(pin) = pin else { return Ok(()) };
    // Only bridge a crash between completion and claim, never replay a
    // claimed attempt.
    let runs = sqlx::query_scalar(
        "SELECT a.run_id FROM maintenance_attempts a JOIN runs r ON r.id=a.run_id
        JOIN maintenance_projects s ON s.project_id=a.project_id AND s.notify_revision=a.notify_revision
        WHERE s.notify_pin=$1 AND NOT r.interrupted AND r.status IN ('verified','failed','blocked')
        AND NOT EXISTS (
            SELECT FROM maintenance_notifications n WHERE n.event_id=a.run_id)
        AND r.finished_at>now()-interval '90 seconds' ORDER BY r.finished_at DESC",
    )
    .bind(pin).fetch_all(&app.db)
    .await?;
    for run in runs {
        finished(app, run);
    }
    Ok(())
}

pub(crate) fn finished(app: &App, run: Uuid) {
    let app = app.clone();
    tokio::spawn(async move {
        static PUBLISHES: Semaphore = Semaphore::const_new(3);
        let permit = tokio::time::timeout(Duration::from_secs(4), PUBLISHES.acquire()).await;
        let Ok(destination) = profile(&app) else {
            return;
        };
        // One atomic check and claim after the review transaction committed.
        // No connection or project lock is held during the HTTPS request.
        let Ok(Some(kind)) = sqlx::query_scalar::<_, String>(include_str!("notify.sql"))
            .bind(run)
            .bind(&destination.pin)
            .fetch_optional(&app.db)
            .await
        else {
            return;
        };
        if let Ok(Ok(_permit)) = permit
            && profile(&app).is_ok_and(|p| p.pin == destination.pin)
            && destination.publish(run, &kind).await.is_some()
        {
            let _ =
                sqlx::query("UPDATE maintenance_notifications SET accepted=true WHERE event_id=$1")
                    .bind(run)
                    .execute(&app.db)
                    .await;
        }
        app.private_changed(LOCAL);
    });
}

/// DevOps asked the owner something. Their phone hears of it once per turn
/// that asks, when they turned notifications on for any project. Nothing of
/// the question leaves the server.
pub(crate) fn question(app: &App, run: Uuid) {
    let app = app.clone();
    tokio::spawn(async move {
        let Ok(destination) = profile(&app) else {
            return;
        };
        let first = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM maintenance_projects WHERE notify_pin=$1)
             AND (SELECT count(DISTINCT created_at)=1 FROM questions WHERE run_id=$2)",
        )
        .bind(&destination.pin)
        .bind(run)
        .fetch_one(&app.db)
        .await;
        if matches!(first, Ok(true)) && destination.publish(run, "question").await.is_none() {
            eprintln!("The notification of a DevOps question was not delivered");
        }
    });
}

#[derive(Deserialize)]
struct Receipt {
    id: String,
    time: u64,
    event: String,
    topic: String,
    message: String,
    click: String,
}

impl Profile {
    async fn publish(&self, run: Uuid, kind: &str) -> Option<()> {
        let message = match kind {
            "blocked" => "Maintenance blocked",
            "integration" => "Maintenance needs integration",
            "question" => "DevOps has a question",
            _ => return None,
        };
        let click = if kind == "question" {
            format!("https://{}/?ops=1", self.address)
        } else {
            format!("https://{}/?review={run}", self.address)
        };
        let client = reqwest::Client::builder()
            .https_only(true)
            .no_proxy()
            .referer(false)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(2))
            .timeout(Duration::from_secs(4))
            .build()
            .ok()?;
        let mut response = client
            .post(&self.server)
            .bearer_auth(&self.token)
            .header("X-Cache", "no")
            .header("X-Firebase", "no")
            .json(&json!({"topic":self.topic, "priority":2, "message":message, "click":click}))
            .send()
            .await
            .ok()?;
        if response.status() != reqwest::StatusCode::OK {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 4096 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        let receipt: Receipt = serde_json::from_slice(&bytes).ok()?;
        (receipt.event == "message"
            && (1..=64).contains(&receipt.id.len())
            && identifier(&receipt.id)
            && receipt.time > 0
            && receipt.topic == self.topic
            && receipt.message == message
            && receipt.click == click)
            .then_some(())
    }
}
