//! Vault API. Everyone works on their own entries only: `person()` first,
//! then `scoped()`, which answers 404 for an entry that is not theirs,
//! whoever asks.
//!
//! The server owner's entries: reveal, delete, reset and base URL changes
//! need physical loopback; create, rotate and metadata edits also work over
//! the Serve socket. A member is never on loopback: they add, rotate, edit,
//! test and delete their own provider and search keys over Serve. A base
//! URL is set once, when they paste the key; no one can send a stored key
//! somewhere else.
//!
//! The password is the server owner's alone: open, set, change and recover
//! work from any of their devices, a start over on this computer only. It
//! comes in the body and never goes out again.
use super::{
    Error, KEY_FILE, Lock, NO_VALUE, State as VaultState, UNREADABLE, UNSAVED, Vault,
    code::Code,
    crypto,
    password::How,
    protected::Password,
    providers::{self, Provider, RESERVED_ALIASES},
    store::{Edit, Failure, NewEntry, Refused, Scope},
};
use crate::{
    Api, ApiError, App,
    auth::{LOCAL, LocalConnection, Operator},
    bad,
    changes::{About, What},
    conflict, denied, missing,
};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use uuid::Uuid;
use zeroize::Zeroizing;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/vault", get(list))
        .route("/api/vault/entries", post(create))
        .route("/api/vault/entries/{id}", post(edit))
        .route("/api/vault/entries/{id}/rotate", post(rotate))
        .route("/api/vault/entries/{id}/delete", post(delete))
        .route("/api/vault/entries/{id}/reveal", post(reveal))
        .route("/api/vault/entries/{id}/test", post(test))
        .route("/api/vault/entries/{id}/test-key", post(test_key))
        .route("/api/vault/open", post(open))
        .route("/api/vault/password", post(password))
        .route("/api/vault/without", post(without))
        .route("/api/vault/reset", post(reset))
        .route(
            "/api/vault/import",
            get(super::import::status).post(super::import::import),
        )
}

const DUPLICATE: &str = "This scope already has an entry with that name or kind.";
const STALE: &str = "This token changed elsewhere. Reload and try again.";
const FIELDS: &str = "Check the request fields.";
const MEMBER_LOCKED: &str = "The vault is locked. Ask the server owner to unlock it.";
const MEMBER_KIND: &str = "Add an AI provider or search key. Other tokens are the server owner's.";
const MEMBER_BASE: &str = "Use the provider's public HTTPS base URL.";

type Caller = (Extension<Operator>, Extension<LocalConnection>);

fn owner(login: &str) -> Api<()> {
    if login == LOCAL {
        Ok(())
    } else {
        Err(denied())
    }
}

/// The server owner, or a member of at least one project.
async fn person(app: &App, login: &str) -> Api<()> {
    if login == LOCAL {
        return Ok(());
    }
    let member: bool = sqlx::query_scalar("SELECT EXISTS(SELECT FROM members WHERE login=$1)")
        .bind(login)
        .fetch_one(&app.db)
        .await?;
    if member { Ok(()) } else { Err(denied()) }
}

fn loopback(local: bool) -> Api<()> {
    if local { Ok(()) } else { Err(denied()) }
}

fn vault() -> Api<&'static Vault> {
    super::get().map(|v| &**v).ok_or_else(|| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Vault unavailable".to_owned(),
        )
    })
}

/// Parse a JSON body without ever echoing its contents in an error.
fn parse<T: DeserializeOwned>(body: &[u8]) -> Api<T> {
    serde_json::from_slice(body).map_err(|_| bad(FIELDS))
}

pub(super) fn failure(f: Failure) -> ApiError {
    match f {
        Failure::Vault(Error::Locked(lock)) => conflict(lock.message()),
        Failure::Vault(Error::NoValue) => conflict(NO_VALUE),
        Failure::Vault(Error::Unreadable) => conflict(UNREADABLE),
        Failure::Vault(Error::KeyFile) => {
            ApiError(StatusCode::INTERNAL_SERVER_ERROR, KEY_FILE.to_owned())
        }
        Failure::Vault(Error::Unsaved) => {
            ApiError(StatusCode::INTERNAL_SERVER_ERROR, UNSAVED.to_owned())
        }
        Failure::Vault(Error::Db(e))
            if e.as_database_error()
                .is_some_and(|db| db.is_unique_violation()) =>
        {
            conflict(DUPLICATE)
        }
        Failure::Vault(Error::Db(e)) => e.into(),
        Failure::Refused(Refused::Stale) => conflict(STALE),
        Failure::Refused(Refused::Invalid(msg)) => bad(msg),
        Failure::Refused(Refused::WriteOnly) => ApiError(
            StatusCode::FORBIDDEN,
            "Integrated tokens are write-only.".to_owned(),
        ),
        Failure::Refused(Refused::Missing) => missing(),
        Failure::Refused(Refused::Conflict(msg)) => conflict(msg),
        Failure::Refused(Refused::Wrong { code }) => bad(if code {
            "That is not the recovery code."
        } else {
            "That is not the password."
        }),
        Failure::Refused(Refused::Wait) => ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many wrong tries. Wait a minute, then try again.".to_owned(),
        ),
        Failure::Refused(Refused::Memory) => ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Too little free memory to check the password. Try again in a moment.".to_owned(),
        ),
    }
}

fn find(kind: &str) -> Api<&'static Provider> {
    providers::find(kind).ok_or_else(|| bad("Choose a supported kind."))
}

/// One of the caller's own entries, after the project-existence and
/// membership check that `list` and `create` apply.
async fn scoped(app: &App, v: &Vault, id: Uuid, login: &str) -> Api<Scope> {
    let scope = v
        .scope(id)
        .await?
        .filter(|s| s.owner_login == login)
        .ok_or_else(missing)?;
    if let Some(pid) = scope.project_id {
        // The owner's project tokens serve the project, a member's only
        // their own runs in it.
        crate::api::access(app, pid, login, login == LOCAL).await?;
    }
    Ok(scope)
}

// ---- validators (no message ever contains the input) ----

/// Bidi overrides, isolates and marks, and zero-width characters: they can
/// make a name or note read differently from what it is.
fn deceptive(c: char) -> bool {
    matches!(c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}'
        | '\u{061C}' | '\u{FEFF}')
}

pub(super) fn name(raw: &str) -> Result<String, &'static str> {
    let name = raw.trim();
    let count = name.chars().count();
    if (1..=80).contains(&count) && !name.chars().any(|c| c.is_control() || deceptive(c)) {
        Ok(name.to_owned())
    } else {
        Err("Use a name of 1 to 80 characters.")
    }
}

pub(super) fn note(raw: &str) -> Result<String, &'static str> {
    let note = raw.trim();
    if note.chars().count() <= 2000
        && note
            .chars()
            .all(|c| (!c.is_control() || matches!(c, '\n' | '\t')) && !deceptive(c))
    {
        Ok(note.to_owned())
    } else {
        Err("Keep the note under 2000 characters.")
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

pub(super) fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64 / 86_400)
}

/// A calendar date (YYYY-MM-DD, UTC) after today and at most ten years out.
pub(super) fn expiry(raw: &str, today: i64) -> Result<String, &'static str> {
    const MSG: &str = "Choose an expiry date after today and within ten years.";
    let parts: Vec<_> = raw.split('-').collect();
    let [y, m, d] = parts.as_slice() else {
        return Err(MSG);
    };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return Err(MSG);
    }
    let num = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| s.parse::<i64>().ok())
            .flatten()
    };
    let (Some(y), Some(m), Some(d)) = (num(y), num(m), num(d)) else {
        return Err(MSG);
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&m) || d < 1 || d > days[m as usize - 1] {
        return Err(MSG);
    }
    let day = days_from_civil(y, m, d);
    if day <= today || day > today + 3653 {
        return Err(MSG);
    }
    Ok(format!("{y:04}-{m:02}-{d:02}"))
}

/// An OpenCode provider id for an openai-compatible entry.
pub(crate) fn alias(raw: &str) -> Result<String, &'static str> {
    let ok = (1..=32).contains(&raw.len())
        && raw.as_bytes()[0].is_ascii_lowercase()
        && raw
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !RESERVED_ALIASES.contains(&raw);
    ok.then(|| raw.to_owned())
        .ok_or("Use a new lowercase provider id: letters, digits and dashes.")
}

fn base_url(raw: &str) -> Result<String, &'static str> {
    // Never the daemon's own listener (the key proxy and probe check again).
    super::proxy::safe_base(raw, super::proxy::daemon_port())
        .then(|| raw.to_owned())
        .ok_or("Use an HTTPS or local loopback base URL without credentials or query.")
}

pub(super) fn models(list: &[String], provider: &str) -> Result<Vec<String>, &'static str> {
    let ok = list.len() <= 200
        && list.iter().enumerate().all(|(i, m)| {
            crate::runner::opencode::valid_model(&format!("{provider}/{m}"))
                && !list[..i].contains(m)
        });
    ok.then(|| list.to_vec())
        .ok_or("List up to 200 distinct model IDs without the provider prefix.")
}

fn optional_expiry(raw: Option<String>) -> Api<Option<String>> {
    raw.filter(|s| !s.is_empty())
        .map(|s| expiry(&s, today()))
        .transpose()
        .map_err(bad)
}

fn reminder(days: Option<i32>) -> Api<Option<i32>> {
    if days.is_some_and(|d| !(0..=3650).contains(&d)) {
        return Err(bad(
            "Choose a reminder between 1 and 3650 days, or 0 for none.",
        ));
    }
    Ok(days)
}

// ---- handlers ----

#[derive(Deserialize)]
struct ListQuery {
    project: Option<Uuid>,
}

async fn list(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    Query(q): Query<ListQuery>,
) -> Api {
    person(&app, &login).await?;
    let mine = login == LOCAL;
    if let Some(pid) = q.project {
        crate::api::access(&app, pid, &login, false).await?;
    }
    let v = vault()?;
    let state = v.state().await;
    let lock = v.lock().await;
    let mut entries = v.list(&login, q.project).await?;
    for entry in &mut entries {
        let p = entry["kind"].as_str().and_then(providers::find);
        entry["integrated"] = json!(p.is_some_and(|p| p.integrated));
        entry["revealable"] = json!(p.is_some_and(|p| p.revealable));
        entry["key_page"] = json!(p.map(|p| super::key_pages::key_page(p.kind)));
        if state == VaultState::Locked {
            entry["locked"] = json!(true);
        }
    }
    // Only the owner can do something about a lock.
    let message = lock.map(|l| match l {
        _ if mine => l.message(),
        Lock::Password => super::MEMBER_WAITS,
        _ => MEMBER_LOCKED,
    });
    Ok(Json(json!({
        "state": state, "lock": lock.filter(|l| mine || *l == Lock::Password), "message": message,
        "protected": mine.then(|| v.protected()),
        "local": local, "manage": local || !mine,
        "entries": entries, "kinds": providers::kinds(mine),
    })))
}

// No Debug: the body carries a value.
#[derive(Deserialize)]
struct CreateRequest {
    name: String,
    kind: String,
    project_id: Option<Uuid>,
    value: String,
    #[serde(default)]
    note: String,
    expires_at: Option<String>,
    /// Remind this many days after each rotation. 0 or absent is off.
    rotate_days: Option<i32>,
    #[serde(default)]
    models: Vec<String>,
    alias: Option<String>,
    base_url: Option<String>,
}

async fn create(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    body: Bytes,
) -> Api {
    person(&app, &login).await?;
    let member = login != LOCAL;
    let mut req: CreateRequest = parse(&body)?;
    let value = Zeroizing::new(std::mem::take(&mut req.value));
    let p = find(&req.kind)?;
    if member && !p.personal() {
        return Err(bad(MEMBER_KIND));
    }
    if !p.scope.allows(req.project_id.is_some()) {
        return Err(bad(if req.project_id.is_some() {
            "Add this kind in Global settings."
        } else {
            "Add this kind in a project's settings."
        }));
    }
    if let Some(pid) = req.project_id {
        crate::api::access(&app, pid, &login, !member).await?;
    }
    let (alias, base_url) = if p.kind == "openai-compatible" {
        // Choosing where the owner's key is sent is loopback-only. A member
        // names a public provider for the key they paste with it.
        let base = req.base_url.as_deref().unwrap_or("");
        if !member {
            loopback(local)?;
        } else if !crate::research::net::policy().provider(base) {
            return Err(bad(MEMBER_BASE));
        }
        (
            Some(alias(req.alias.as_deref().unwrap_or("")).map_err(bad)?),
            Some(base_url(base).map_err(bad)?),
        )
    } else if req.alias.is_some() || req.base_url.is_some() {
        return Err(bad(
            "Only OpenAI-compatible entries take an alias and base URL.",
        ));
    } else {
        (None, None)
    };
    let models = if req.models.is_empty() {
        vec![]
    } else {
        let Some(ai) = &p.ai else {
            return Err(bad("Only AI provider entries list models."));
        };
        if req.project_id.is_some() {
            return Err(bad("Set models on the global entry."));
        }
        let id = alias.as_deref().unwrap_or(ai.opencode_id);
        models(&req.models, id).map_err(bad)?
    };
    let new = NewEntry {
        owner: login.clone(),
        name: name(&req.name).map_err(bad)?,
        note: note(&req.note).map_err(bad)?,
        expires: optional_expiry(req.expires_at)?,
        remind: reminder(req.rotate_days)?.unwrap_or(0),
        provider: p,
        project: req.project_id,
        models,
        alias,
        base_url,
    };
    let made = vault()?
        .create(new, &value, !local)
        .await
        .map_err(failure)?;
    // Their model lists follow their keys on every open screen.
    app.private_changed_in(&login, What::about(About::Settings));
    crate::models::defaults::refresh(&app, &login);
    Ok(Json(made))
}

#[derive(Deserialize)]
struct EditRequest {
    /// The entry's `revision` from the listing. With another base URL a stale
    /// one returns 409; anything else is saved as sent.
    revision: i32,
    name: Option<String>,
    note: Option<String>,
    expires_at: Option<String>,
    /// 0 turns the reminder off.
    rotate_days: Option<i32>,
    models: Option<Vec<String>>,
    base_url: Option<String>,
}

async fn edit(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Api {
    person(&app, &login).await?;
    let req: EditRequest = parse(&body)?;
    let v = vault()?;
    let Scope {
        kind,
        project_id: project,
        alias,
        ..
    } = scoped(&app, v, id, &login).await?;
    let p = find(&kind)?;
    let base_url = match req.base_url {
        Some(url) if p.kind == "openai-compatible" => {
            loopback(local)?;
            Some(base_url(&url).map_err(bad)?)
        }
        Some(_) => return Err(bad("Only OpenAI-compatible entries take a base URL.")),
        None => None,
    };
    let models = match req.models {
        Some(list) => {
            let Some(ai) = &p.ai else {
                return Err(bad("Only AI provider entries list models."));
            };
            if project.is_some() && !list.is_empty() {
                return Err(bad("Set models on the global entry."));
            }
            Some(models(&list, alias.as_deref().unwrap_or(ai.opencode_id)).map_err(bad)?)
        }
        None => None,
    };
    let expires = match req.expires_at {
        Some(raw) if raw.is_empty() => Some(raw),
        raw => optional_expiry(raw)?,
    };
    let edit = Edit {
        name: req.name.as_deref().map(name).transpose().map_err(bad)?,
        note: req.note.as_deref().map(note).transpose().map_err(bad)?,
        expires,
        remind: reminder(req.rotate_days)?,
        models,
        base_url,
    };
    let done = v
        .edit(id, req.revision, edit, !local)
        .await
        .map_err(failure)?;
    app.private_changed_in(&login, What::about(About::Settings));
    crate::models::defaults::refresh(&app, &login);
    Ok(Json(done))
}

#[derive(Deserialize)]
struct RotateRequest {
    value: String,
    version: i32,
    /// Changes the reminder with the value; absent keeps it, 0 turns it off.
    rotate_days: Option<i32>,
}

async fn rotate(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Api {
    person(&app, &login).await?;
    let mut req: RotateRequest = parse(&body)?;
    let value = Zeroizing::new(std::mem::take(&mut req.value));
    let v = vault()?;
    scoped(&app, v, id, &login).await?;
    let remind = reminder(req.rotate_days)?;
    let done = v
        .rotate(id, req.version, &value, remind, providers::find, !local)
        .await
        .map_err(failure)?;
    // Other tabs must re-read Check in and its badge after the rotation commits.
    app.private_changed_in(&login, What::about(About::Attention));
    Ok(Json(done))
}

#[derive(Deserialize)]
struct VersionRequest {
    version: i32,
}

async fn delete(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Api {
    person(&app, &login).await?;
    if login == LOCAL {
        loopback(local)?;
    }
    let req: VersionRequest = parse(&body)?;
    let v = vault()?;
    scoped(&app, v, id, &login).await?;
    v.delete(id, req.version, !local).await.map_err(failure)?;
    app.private_changed_in(&login, What::about(About::Settings));
    crate::models::defaults::refresh(&app, &login);
    Ok(Json(json!({})))
}

async fn reveal(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    Path(id): Path<Uuid>,
) -> Api {
    owner(&login)?;
    loopback(local)?;
    let v = vault()?;
    scoped(&app, v, id, &login).await?;
    let secret = v.reveal(id, providers::find).await.map_err(failure)?;
    Ok(Json(json!({"value": secret.expose()})))
}

/// Check the stored key with the provider. Allowed over Serve; only the
/// outcome is returned, never provider text.
#[derive(Deserialize)]
struct TestKey {
    revision: i32,
    test_key: bool,
}

async fn test_key(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Api {
    person(&app, &login).await?;
    let request: TestKey = parse(&body)?;
    let v = vault()?;
    scoped(&app, v, id, &login).await?;
    let mut tx = app.db.begin().await?;
    sqlx::query(
        "UPDATE vault_entries SET test_key=$1,revision=revision+1
                 WHERE id=$2 AND revision=$3 AND owner_login=$4 RETURNING id",
    )
    .bind(request.test_key)
    .bind(id)
    .bind(request.revision)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| conflict(STALE))?;
    super::store::event(&mut tx, Some(id), "edit", !local).await?;
    tx.commit().await?;
    app.private_changed_in(
        &login,
        crate::changes::What::about(crate::changes::About::Attention),
    );
    Ok(Json(json!({"test_key": request.test_key})))
}

async fn test(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    Path(id): Path<Uuid>,
) -> Api {
    person(&app, &login).await?;
    let v = vault()?;
    scoped(&app, v, id, &login).await?;
    let (status, checked_at) = super::probe::test(v, id, !local).await.map_err(failure)?;
    crate::models::defaults::refresh(&app, &login);
    Ok(Json(
        json!({"check_status": status, "checked_at": checked_at}),
    ))
}

// No Debug on these: the bodies carry a password or the recovery code.
#[derive(Deserialize)]
struct OpenRequest {
    password: Zeroizing<String>,
}

/// Enter the password after a start of the computer. Everything that waited
/// for it goes on.
async fn open(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    body: Bytes,
) -> Api {
    owner(&login)?;
    let req: OpenRequest = parse(&body)?;
    let password = Password::typed(&req.password).map_err(bad)?;
    let v = vault()?;
    finished(tokio::spawn(v.unlock(password, !local)).await)?;
    opened(&app);
    Ok(Json(json!({"state": v.state().await})))
}

/// The vault has its values again, or for the first time: whoever waits for
/// them looks again now.
fn opened(app: &App) {
    app.changed_in(What::about(About::Settings));
    crate::scheduler::wake();
    crate::research::wake();
    crate::github::draft::wake();
    crate::github::merge::wake();
    crate::github::watch::wake();
    crate::github::found::wake();
    crate::conductor::parallel::wake();
    crate::models::defaults::refresh(app, LOCAL);
}

/// A change goes on when the page that asked for it is closed meanwhile.
fn finished<T>(done: Result<Result<T, Failure>, tokio::task::JoinError>) -> Api<T> {
    done.map_err(|_| failure(Error::Unsaved.into()))?
        .map_err(failure)
}

#[derive(Deserialize)]
struct PasswordRequest {
    password: Zeroizing<String>,
    /// The new recovery code, made by the page and saved by the person.
    code: Zeroizing<String>,
    /// To change it: the password until now.
    current: Option<Zeroizing<String>>,
    /// Or, when it is lost, the recovery code until now.
    recovery: Option<Zeroizing<String>>,
}

fn chosen(password: &str, code: &str) -> Api<(Password, Code)> {
    Ok((
        Password::chosen(password).map_err(bad)?,
        Code::read(code).ok_or_else(|| bad("Check the recovery code."))?,
    ))
}

/// Set the first password, change it, or recover with the code.
async fn password(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    body: Bytes,
) -> Api {
    owner(&login)?;
    let req: PasswordRequest = parse(&body)?;
    let (password, code) = chosen(&req.password, &req.code)?;
    let how = match (&req.current, &req.recovery) {
        (None, None) => How::Set,
        (Some(old), None) => How::Change(Password::typed(old).map_err(bad)?),
        (None, Some(old)) => {
            How::Recover(Code::read(old).ok_or_else(|| bad("That is not the recovery code."))?)
        }
        _ => return Err(bad(FIELDS)),
    };
    let v = vault()?;
    finished(tokio::spawn(v.relock(how, password, code, !local)).await)?;
    opened(&app);
    Ok(Json(json!({"state": VaultState::Ready})))
}

/// Go without a password: the notice goes, the Vault page keeps saying it.
async fn without(State(app): State<App>, (Extension(Operator(login)), _): Caller) -> Api {
    owner(&login)?;
    sqlx::query("UPDATE vault_keys SET go_without=true WHERE id=1")
        .execute(&app.db)
        .await?;
    app.private_changed_in(
        &login,
        crate::changes::What::about(crate::changes::About::Attention),
    );
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct ResetRequest {
    confirm: String,
    password: Zeroizing<String>,
    code: Zeroizing<String>,
}

/// Password and code are both lost, or the key file is: every value goes, and
/// the vault starts over with a new password.
async fn reset(
    State(app): State<App>,
    (Extension(Operator(login)), Extension(LocalConnection(local))): Caller,
    body: Bytes,
) -> Api {
    owner(&login)?;
    loopback(local)?;
    let req: ResetRequest = parse(&body)?;
    if req.confirm != "reset" {
        return Err(bad("Type reset to confirm."));
    }
    let (password, code) = chosen(&req.password, &req.code)?;
    let v = vault()?;
    let kept = finished(tokio::spawn(v.relock(How::Over, password, code, !local)).await)?;
    let kept_readable = kept
        .as_ref()
        .is_some_and(|name| crypto::readable_file(&v.path.with_file_name(name)));
    opened(&app);
    Ok(Json(
        json!({"state": VaultState::Ready, "kept": kept, "kept_readable": kept_readable}),
    ))
}

impl From<Error> for ApiError {
    fn from(e: Error) -> Self {
        failure(Failure::Vault(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_notes() {
        assert_eq!(name("  Deploy token ").unwrap(), "Deploy token");
        assert!(name("").is_err() && name("   ").is_err());
        assert!(name(&"n".repeat(80)).is_ok() && name(&"n".repeat(81)).is_err());
        assert!(name(&"é".repeat(80)).is_ok());
        assert!(name("tab\there").is_err() && name("line\nbreak").is_err());
        assert_eq!(note("").unwrap(), "");
        assert!(note("rotate monthly\n\tsee runbook").is_ok());
        assert!(note(&"x".repeat(2000)).is_ok() && note(&"x".repeat(2001)).is_err());
        assert!(note("esc\u{1b}[2J").is_err());
        // Bidi overrides, isolates, marks and zero-width characters.
        for c in [
            '\u{202E}', '\u{202A}', '\u{2066}', '\u{2069}', '\u{200F}', '\u{200B}', '\u{200D}',
            '\u{2060}', '\u{FEFF}', '\u{061C}',
        ] {
            assert!(name(&format!("evil{c}name")).is_err(), "{c:?}");
            assert!(note(&format!("evil{c}note")).is_err(), "{c:?}");
        }
        assert!(name("Ünïcode ✓ name").is_ok());
    }

    #[test]
    fn expiry_bounds() {
        let today = days_from_civil(2026, 12, 21);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(expiry("2026-12-22", today).unwrap(), "2026-12-22");
        assert!(expiry("2026-12-21", today).is_err());
        assert!(expiry("2020-01-01", today).is_err());
        assert!(expiry("2036-12-18", today).is_ok());
        assert!(expiry("2036-12-31", today).is_err());
        assert!(expiry("2028-02-29", today).is_ok());
        assert!(expiry("2027-02-29", today).is_err());
        assert!(expiry("2100-02-29", 0).is_err());
        for bad in [
            "",
            "2027",
            "2027-1-01",
            "2027-13-01",
            "2027-00-10",
            "2027-04-31",
            "27-01-01",
            "2027-01-01T00:00",
            "+027-01-01",
            "2027-01-0a",
            "2027/01/01",
        ] {
            assert!(expiry(bad, today).is_err(), "{bad}");
        }
        assert!(super::today() > days_from_civil(2025, 1, 1));
    }

    #[test]
    fn aliases_and_models() {
        assert_eq!(alias("my-proxy2").unwrap(), "my-proxy2");
        for bad in [
            "",
            "Upper",
            "2start",
            "has space",
            "slash/x",
            "openai",
            "ollama-cloud",
            "groq",
            "github-copilot",
            "bedrock",
            "opencode",
        ] {
            assert!(alias(bad).is_err(), "{bad}");
        }
        assert!(alias(&"a".repeat(33)).is_err());
        let list = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(models(&list(&["gpt-5", "o4-mini"]), "openai").is_ok());
        assert!(models(&list(&["gpt-5", "gpt-5"]), "openai").is_err());
        assert!(models(&list(&["has space"]), "openai").is_err());
        assert!(models(&list(&[""]), "openai").is_err());
        assert!(models(&vec!["m".to_owned(); 1], "openai").is_ok());
        let many: Vec<_> = (0..201).map(|i| format!("m{i}")).collect();
        assert!(models(&many, "openai").is_err());
        assert!(base_url("https://llm.example.test/v1").is_ok());
        assert!(base_url("http://127.0.0.1:8080/v1").is_ok());
        assert!(base_url("http://llm.example.test/v1").is_err());
        assert!(base_url("https://user:pw@llm.example.test/v1").is_err());
    }

    #[test]
    fn bodies_never_echo_values() {
        let secret = "sk-test-echo-check-123";
        for body in [
            format!(r#"{{"value":{secret:?},"version":"{secret}"}}"#),
            format!(r#"{{"value":{secret:?}"#),
            format!(r#"{{"value":{secret:?},"version":1,"x":"#),
        ] {
            let err = parse::<RotateRequest>(body.as_bytes()).err().unwrap();
            assert_eq!(err.1, FIELDS);
            assert!(!err.1.contains("sk-test"));
        }
    }
}
