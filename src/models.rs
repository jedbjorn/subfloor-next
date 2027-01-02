//! Lead requests, host quota readings and per-operator reported usage.
//! The drawer reads PostgreSQL. Explicit refresh and reserve checks can query
//! the operator’s own provider CLIs without starting a model turn.
//! The catalog lists each harness's models for the lead pickers.
mod catalog;
pub(crate) use catalog::probe_slot;
pub(crate) mod defaults;
mod fresh;
pub(crate) mod named;
mod next;
mod presets;
mod probe;
pub(crate) mod reserve;
pub(crate) use catalog::Listing;

use crate::{
    Api, App,
    auth::Operator,
    bad,
    changes::{About, What},
    conflict, denied,
    runner::opencode,
};
use axum::{
    Json, Router,
    extract::{Extension, State},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction, types::Json as DbJson};
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/models", get(read))
        .route("/api/models/refresh", post(refresh))
        .route(
            "/api/models/available",
            get(catalog::read).post(catalog::refresh),
        )
        .route("/api/models/next", get(next::read))
        .route("/api/defaults/presets", post(presets::save_global))
        .route("/api/projects/{id}/presets", post(presets::save))
        .route("/api/projects/{id}/presets/fill", post(presets::fill))
}

#[derive(Default, Deserialize, Serialize)]
pub struct Selection {
    pub(crate) workload: String,
    provider: Option<String>,
    expected_provider: Option<String>,
    expected: Option<Lead>,
    expected_fallback: Option<Fallback>,
    continue_from: Option<Uuid>,
    /// The composer offered the original lead of this chat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    back_to_first: bool,
    model: Option<String>,
    effort: Option<String>,
    /// What stands behind a lead the host names itself (maintenance). A
    /// request never carries it: a hand-picked model has no fallback.
    #[serde(skip)]
    behind: Option<Fallback>,
}

/// The models `provider` (`codex` or `claude`) offers `login` now, from the
/// same cached listing the lead pickers use.
pub(crate) async fn available(app: &App, login: &str, provider: &'static str) -> catalog::Listing {
    catalog::listing(app, login, provider, false).await
}

/// Every preset `login` works with in `project`, its own or their global one:
/// role, model and fallback.
pub(crate) async fn saved(
    app: &App,
    project: Uuid,
    login: &str,
) -> sqlx::Result<Vec<(String, Lead, Option<Fallback>)>> {
    let rows = sqlx::query_as::<
        _,
        (
            String,
            String,
            Option<String>,
            Option<String>,
            Option<DbJson<Fallback>>,
        ),
    >(
        "SELECT role,provider,model,effort,fallback FROM effective_presets
         WHERE project_id=$1 AND login=$2 ORDER BY role,workload",
    )
    .bind(project)
    .bind(login)
    .fetch_all(&app.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(role, provider, model, effort, fallback)| {
            let lead = Lead {
                provider,
                model,
                effort,
            };
            (role, lead, fallback.map(|f| f.0))
        })
        .collect())
}

/// The models of a row for work without a chat: the preset of `login` in
/// `project`, else the role's default row, else the host's own model. None:
/// nothing in the row is connected.
pub(crate) async fn standing(
    app: &App,
    project: Uuid,
    login: &str,
    role: &str,
) -> sqlx::Result<Option<Policy>> {
    let preset = sqlx::query_as::<_, Stored>(
        "SELECT provider,model,effort,fallback FROM effective_presets
         WHERE project_id=$1 AND login=$2 AND role=$3 AND workload='medium'",
    )
    .bind(project)
    .bind(login)
    .bind(role)
    .fetch_optional(&app.db)
    .await?;
    let (lead, fallback) = match preset {
        Some(preset) => (preset.lead, preset.fallback.map(|f| f.0)),
        None if app.cfg.role_defaults() => match defaults::choice(app, login, role).await {
            Some(choice) => choice,
            None => return Ok(None),
        },
        None => {
            let host = Lead {
                provider: "codex".into(),
                model: app.cfg.model.clone(),
                effort: app.cfg.effort.clone(),
            };
            (host, None)
        }
    };
    Ok(Policy::of(
        std::iter::once(lead.clone()).chain(fallback.iter().flat_map(|f| f.leads().cloned())),
        fallback.as_ref().is_some_and(|f| f.allow_unknown),
        fallback.as_ref().is_some_and(|f| f.standard),
    ))
}

/// Whether this model takes pictures, as its harness says. Claude Code takes
/// them on every model it runs and lists no exception. None: not said.
pub(crate) async fn sees(
    app: &App,
    login: &str,
    provider: &str,
    model: Option<&str>,
) -> Option<bool> {
    match provider {
        "claude" => Some(true),
        "codex" => available(app, login, "codex").await.sees(model),
        "opencode" => opencode::sees(&app.cfg, login, model?).await,
        _ => None,
    }
}

/// The newest listed Codex release of `family` with `effort`.
pub(crate) fn newest_release(rows: &[Value], family: &str, effort: &str) -> Option<String> {
    presets::families::newest(rows, family, effort)
}

/// The Codex release family of a model id (`sol` for `gpt-6.2-sol`).
pub(crate) fn release_family(id: &str) -> Option<&str> {
    presets::families::family(id)
}

/// The numbered version of a Codex release in the given family.
pub(crate) fn release_version(id: &str, family: &str) -> Option<[u16; 3]> {
    presets::families::version(id, family)
}

fn model_id(id: &str) -> bool {
    id.len() <= 128
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:/~".contains(&b))
}

fn effort_level(s: &str) -> bool {
    matches!(s, "none" | "minimal" | "low" | "medium" | "high" | "xhigh")
}

impl Selection {
    fn names_model(&self) -> bool {
        self.provider.is_some() && self.model.is_some()
    }

    pub(crate) fn preset(workload: &str) -> Self {
        Self {
            workload: workload.into(),
            ..Self::default()
        }
    }

    pub(crate) fn has_preview(&self) -> bool {
        self.expected.is_some()
    }

    /// A seat of its own, with the model the person saw.
    pub(crate) fn seat_choice(&self) -> bool {
        self.expected.is_some() && self.continue_from.is_none()
    }

    /// The same model, for work of this size.
    pub(crate) fn sized(mut self, workload: &str) -> Self {
        self.workload = workload.into();
        self
    }

    /// The model named by hand, if one was.
    pub(crate) fn named(&self) -> Option<Lead> {
        Some(Lead {
            provider: self.provider.clone()?,
            model: self.model.clone(),
            effort: self.effort.clone(),
        })
    }

    /// The previous turn's lead, as a follow-up keeps it.
    pub(crate) fn continuing(workload: String, previous: Uuid) -> Self {
        Self {
            workload,
            continue_from: Some(previous),
            ..Self::default()
        }
    }

    pub(crate) fn saved(workload: String, expected: Lead, fallback: Option<Fallback>) -> Self {
        Self {
            workload,
            expected: Some(expected),
            expected_fallback: fallback,
            ..Self::default()
        }
    }

    /// With the leads that may take over from the one named here.
    pub(crate) fn behind(mut self, fallback: Option<Fallback>) -> Self {
        self.behind = fallback;
        self
    }

    pub(crate) fn medium(lead: Option<Lead>) -> Self {
        Self {
            workload: "medium".into(),
            provider: lead.as_ref().map(|l| l.provider.clone()),
            model: lead.as_ref().and_then(|l| l.model.clone()),
            effort: lead.and_then(|l| l.effort),
            ..Self::default()
        }
    }

    fn custom(&self) -> bool {
        self.provider.is_some() || self.model.is_some() || self.effort.is_some()
    }

    fn validate(&self, provider: &str) -> Api<()> {
        validate_workload(&self.workload)?;
        // A preset or continue_from supplies the entire previous choice.
        // A new manual OpenCode selection must include its own model.
        if self.custom() {
            validate_lead(provider, self.model.as_deref(), self.effort.as_deref())?;
        }
        Ok(())
    }
}

/// Read a cold default before reserving a connection for the submission.
/// The role and workload used here are also checked when the run is assigned.
pub(crate) async fn prepare_default(
    app: &App,
    project: Uuid,
    login: &str,
    conversation: Option<Uuid>,
    role: Option<&str>,
    selection: Option<&Selection>,
) -> Api<()> {
    if !app.cfg.role_defaults()
        || selection.is_some_and(|s| s.names_model() || s.continue_from.is_some())
    {
        return Ok(());
    }
    let role = sqlx::query_scalar::<_, String>(
        "SELECT coalesce(c.role,$4) FROM members m
         LEFT JOIN conversations c ON c.id=$3 AND c.project_id=m.project_id AND c.owner_login=m.login
         WHERE m.project_id=$1 AND m.login=$2 AND ($3 IS NULL OR c.id IS NOT NULL)",
    )
    .bind(project)
    .bind(login)
    .bind(conversation)
    .bind(role.unwrap_or("DEV"))
    .fetch_optional(&app.db)
    .await?;
    if let Some(role) = role {
        if defaults::was_read_for(login, &role) {
            return Ok(());
        }
        let saved = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM effective_presets WHERE project_id=$1 AND login=$2 AND role=$3
             AND ($4::text IS NULL OR workload=$4))",
        )
        .bind(project)
        .bind(login)
        .bind(&role)
        .bind(selection.map(|s| s.workload.as_str()))
        .fetch_one(&app.db)
        .await?;
        if !saved {
            defaults::for_launch(app, login, &role, false).await;
        }
    }
    Ok(())
}

/// The preset a seat of new work starts from when nobody named one: the
/// usual size, or the nearest one this person saved for the role, here or for
/// all projects. Without a saved one every size is the role's default row.
/// `seat` in web/src/models.svelte.ts shows the same.
pub(crate) async fn seat(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    login: &str,
    role: &str,
    usual: &'static str,
) -> sqlx::Result<Selection> {
    let workload = saved_size(tx, project, login, role, usual).await?;
    Ok(Selection::preset(workload.unwrap_or(usual)))
}

async fn saved_size(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    login: &str,
    role: &str,
    usual: &'static str,
) -> sqlx::Result<Option<&'static str>> {
    let saved: Vec<String> = sqlx::query_scalar(
        "SELECT workload FROM effective_presets WHERE project_id=$1 AND login=$2 AND role=$3",
    )
    .bind(project)
    .bind(login)
    .bind(role)
    .fetch_all(&mut **tx)
    .await?;
    let order = [usual, "big", "medium", "quick"];
    Ok(order.into_iter().find(|w| saved.iter().any(|s| s == w)))
}

fn validate_workload(workload: &str) -> Api<()> {
    if !matches!(workload, "big" | "medium" | "quick" | "question") {
        return Err(bad("Choose a workload."));
    }
    Ok(())
}

pub(crate) fn validate_lead(provider: &str, model: Option<&str>, effort: Option<&str>) -> Api<()> {
    if model.is_some_and(|s| !model_id(s)) {
        return Err(bad("Enter a model ID without spaces or command options."));
    }
    let valid = match provider {
        "codex" => effort.is_none_or(effort_level),
        "claude" => effort.is_none_or(claude_effort),
        "opencode" => {
            if !model.is_some_and(opencode::valid_model) {
                return Err(bad("OpenCode requires a provider/model ID."));
            }
            effort.is_none_or(opencode_effort)
        }
        _ => return Err(bad("Choose a supported provider.")),
    };
    if !valid {
        return Err(bad("Choose a valid effort level for this provider."));
    }
    Ok(())
}

pub(crate) async fn check_opencode(app: &App, login: &str, model: Option<&str>) -> Api<()> {
    opencode::check(&app.cfg, login, None, model)
        .await
        .map_err(|e| bad(&e.to_string()))
}

/// OpenCode names its own levels, one set for each model.
pub(crate) fn opencode_effort(s: &str) -> bool {
    (1..=24).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
}

fn claude_effort(s: &str) -> bool {
    matches!(s, "low" | "medium" | "high" | "xhigh" | "max")
}

#[derive(sqlx::FromRow, Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub(crate) struct Lead {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Fallback {
    #[serde(flatten)]
    pub(crate) lead: Lead,
    #[serde(default)]
    pub(crate) allow_unknown: bool,
    /// The leads after this one, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) more: Vec<Lead>,
    /// From the role's default row (`defaults`), not from a saved preset.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) standard: bool,
}

impl Fallback {
    /// Every lead behind the first choice, in order.
    pub(crate) fn leads(&self) -> impl Iterator<Item = &Lead> {
        std::iter::once(&self.lead).chain(&self.more)
    }

    /// One a person saved: any provider, in the order they gave.
    pub(crate) fn validate(&self) -> Api<()> {
        if self.standard {
            return Err(bad("Name each fallback of a saved preset."));
        }
        for lead in self.leads() {
            validate_lead(
                &lead.provider,
                lead.model.as_deref(),
                lead.effort.as_deref(),
            )?;
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Policy {
    pub primary: Lead,
    pub fallback: Fallback,
}

impl Policy {
    /// These models in order. One alone stands behind itself.
    pub(crate) fn of(
        leads: impl IntoIterator<Item = Lead>,
        allow_unknown: bool,
        standard: bool,
    ) -> Option<Self> {
        let mut leads = leads.into_iter();
        let primary = leads.next()?;
        Some(Self {
            fallback: Fallback {
                lead: leads.next().unwrap_or_else(|| primary.clone()),
                allow_unknown,
                more: leads.collect(),
                standard,
            },
            primary,
        })
    }

    /// All of them in order, the first one included.
    pub(crate) fn leads(&self) -> impl Iterator<Item = &Lead> {
        std::iter::once(&self.primary).chain(self.fallback.leads())
    }

    /// Start with the chat's current model. All the others stay in preset
    /// order, including the first one if it is not the current one.
    pub(crate) fn prefer(mut self, current: Lead) -> Self {
        if self.primary != current {
            self.fallback.more = self
                .fallback
                .leads()
                .filter(|l| **l != current)
                .cloned()
                .collect();
            self.fallback.lead = self.primary;
            self.primary = current;
        }
        self
    }
}

impl Lead {
    /// The allowance this lead draws on: its CLI's account, or for OpenCode
    /// the one key that serves the model.
    pub(crate) fn meter(&self) -> String {
        match self.model.as_deref().and_then(|m| m.split_once('/')) {
            Some((key, _)) if self.provider == "opencode" => format!("opencode/{key}"),
            _ => self.provider.clone(),
        }
    }
}

#[derive(sqlx::FromRow)]
struct Stored {
    #[sqlx(flatten)]
    lead: Lead,
    fallback: Option<DbJson<Fallback>>,
}

#[derive(sqlx::FromRow)]
struct Previous {
    id: Uuid,
    workload: Option<String>,
    #[sqlx(flatten)]
    lead: Lead,
    model_override: bool,
    lead_policy: Option<DbJson<Policy>>,
}

fn resolve(host: Lead, preset: Option<Lead>, selection: Option<&Selection>) -> Api<Lead> {
    let provider = selection
        .and_then(|s| s.provider.as_deref())
        .or_else(|| preset.as_ref().map(|p| p.provider.as_str()))
        .unwrap_or("codex");
    if let Some(s) = selection {
        s.validate(provider)?;
        if s.expected_provider
            .as_deref()
            .is_some_and(|p| p != provider)
        {
            return Err(conflict(
                "Provider changed on another client. Check the preset in Settings.",
            ));
        }
    }
    // Both layers inherit only within the chosen provider. In particular,
    // SF_MODEL and SF_EFFORT are strictly Codex settings.
    let preset = preset.as_ref().filter(|p| p.provider == provider);
    let host = (host.provider == provider).then_some(host);
    // OpenCode's levels belong to one model: a manual choice brings its own.
    let own = provider == "opencode" && selection.is_some_and(Selection::custom);
    Ok(Lead {
        provider: provider.into(),
        model: selection
            .and_then(|s| s.model.clone())
            .or_else(|| preset.and_then(|p| p.model.clone()))
            .or_else(|| host.as_ref().and_then(|h| h.model.clone())),
        effort: selection
            .and_then(|s| s.effort.clone())
            .or_else(|| preset.filter(|_| !own).and_then(|p| p.effort.clone()))
            .or_else(|| host.and_then(|h| h.effort)),
    })
}

/// A default row's later models may change between the preview and the
/// launch, as when a list was read again. The person confirmed the first.
fn same_fallback(shown: Option<&Fallback>, now: Option<&Fallback>) -> bool {
    let standard = |f: Option<&Fallback>| f.is_none_or(|f| f.standard);
    shown == now || (standard(shown) && standard(now))
}

pub async fn select(
    app: &App,
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    login: &str,
    role: &str,
    run_id: Option<Uuid>,
    selection: Option<&Selection>,
) -> Api<(Lead, bool, Option<Fallback>)> {
    let workload = selection.map(|s| s.workload.as_str());
    let (lead, custom, fallback) = if let Some(previous) = selection.and_then(|s| s.continue_from) {
        let run_id = run_id.ok_or_else(|| bad("PLN and REV need fresh sessions."))?;
        // A preset edit should never silently switch a conversation’s model.
        // submit() holds the conversation lock and has checked its project and owner.
        let last = sqlx::query_as::<_, Previous>(
            "SELECT id,workload,provider,model,effort,model_override,
                    coalesce(lead_policy->'original',lead_policy) AS lead_policy FROM runs
             WHERE conversation_id=(SELECT conversation_id FROM runs WHERE id=$1) AND id<>$1
               AND live_drive IS NULL -- REV's model for one turn, not the chat's
             ORDER BY created_at DESC,id DESC LIMIT 1",
        )
        .bind(run_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| bad("Start a conversation before continuing a previous turn."))?;
        // A turn launched without a choice has none stored; the host goes on as medium.
        let same = last.workload.as_deref().unwrap_or("medium") == workload.unwrap_or("medium");
        if last.id != previous || !same {
            return Err(conflict(
                "The conversation changed. Review the latest turn and try again.",
            ));
        }
        let (lead, fallback) = match last.lead_policy {
            Some(DbJson(policy)) => {
                let next = if selection.is_some_and(|s| s.back_to_first) {
                    policy
                } else {
                    policy.prefer(last.lead)
                };
                (next.primary, Some(next.fallback))
            }
            None => (last.lead, None),
        };
        if let Some(s) = selection {
            s.validate(&lead.provider)?;
            if s.custom() || s.expected_provider.is_some() {
                return Err(bad("Choose a new lead or continue the previous one."));
            }
        }
        (lead, last.model_override, fallback)
    } else {
        let mut preset = sqlx::query_as::<_, Stored>(
            "SELECT provider,model,effort,fallback FROM effective_presets
             WHERE project_id=$1 AND login=$2 AND role=$3 AND workload=$4",
        )
        .bind(project)
        .bind(login)
        .bind(role)
        .bind(workload)
        .fetch_optional(&mut **tx)
        .await?;
        let host = Lead {
            provider: "codex".into(),
            model: app.cfg.model.clone(),
            effort: app.cfg.effort.clone(),
        };
        let custom = selection.is_some_and(Selection::custom);
        // Without a preset of its own, a role uses its default row.
        // `preset()` in web/src/models.svelte.ts shows the same.
        let row = preset.is_none() && app.cfg.role_defaults();
        if row {
            let choice = defaults::for_launch(
                app,
                login,
                role,
                selection.is_some_and(Selection::names_model),
            )
            .await;
            if choice.is_none() && !selection.is_some_and(|s| s.provider.is_some()) {
                return Err(bad(defaults::CONNECT));
            }
            preset = choice.map(|(lead, fallback)| Stored {
                lead,
                fallback: fallback.map(DbJson),
            });
        }
        let fallback = if custom {
            selection.and_then(|s| s.behind.clone())
        } else {
            preset
                .as_ref()
                .and_then(|p| p.fallback.as_deref())
                .cloned()
                .map(|mut choice| {
                    if !choice.standard {
                        let own = std::iter::once(&mut choice.lead).chain(&mut choice.more);
                        for lead in own.filter(|lead| lead.provider == "codex") {
                            lead.model = lead.model.take().or_else(|| host.model.clone());
                            lead.effort = lead.effort.take().or_else(|| host.effort.clone());
                        }
                    }
                    choice
                })
        };
        // A default model without effort levels runs without one: the host's
        // Codex settings belong to presets that leave them open.
        let host = match &preset {
            Some(p) if row && !custom => p.lead.clone(),
            _ => host,
        };
        (
            resolve(host, preset.map(|p| p.lead), selection)?,
            custom,
            fallback,
        )
    };
    if let Some(s) = selection
        && let Some(shown) = &s.expected
        && (shown != &lead || !same_fallback(s.expected_fallback.as_ref(), fallback.as_ref()))
    {
        return Err(conflict(
            "The preset changed. Check the lead before sending again.",
        ));
    }
    // With a fallback, routing takes the next model when this one is gone.
    if lead.provider == "opencode" && fallback.is_none() {
        check_opencode(app, login, lead.model.as_deref()).await?;
    }
    Ok((lead, custom, fallback))
}

/// Also returns whether models stand behind the lead: `Some(true)` when they
/// are the role's defaults, `Some(false)` when a saved fallback.
pub async fn assign(
    app: &App,
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    login: &str,
    role: &str,
    run_id: Uuid,
    selection: Option<&Selection>,
) -> Api<(Lead, Option<bool>)> {
    // Nobody chose for a turn another role's message opened, or one that
    // answers a closed chat: it starts from the person's Question preset, else
    // the nearest size they saved for the role.
    let own = match selection {
        None => saved_size(tx, project, login, role, "question")
            .await?
            .map(Selection::preset),
        Some(_) => None,
    };
    let selection = selection.or(own.as_ref());
    let workload = selection.map(|s| s.workload.as_str());
    let (lead, custom, fallback) =
        select(app, tx, project, login, role, Some(run_id), selection).await?;
    let standard = fallback.as_ref().map(|f| f.standard);
    let policy = fallback.map(|fallback| {
        DbJson(Policy {
            primary: lead.clone(),
            fallback,
        })
    });
    sqlx::query(
        // Keep the launch policy for routing and the original order for a
        // later switch back, even if the saved preset has since been edited.
        "UPDATE runs SET workload=$2,provider=$3,model=$4,effort=$5,model_override=$6,
            lead_policy=$7::jsonb || coalesce((
                SELECT jsonb_build_object('original',original)
                FROM (SELECT coalesce(lead_policy->'original',lead_policy) AS original FROM runs WHERE id=$8) prior
                WHERE original->'primary' <> $7->'primary'
            ),'{}') WHERE id=$1",
    )
    .bind(run_id)
    .bind(workload)
    .bind(&lead.provider)
    .bind(&lead.model)
    .bind(&lead.effort)
    .bind(custom)
    .bind(policy)
    .bind(selection.and_then(|s| s.continue_from))
    .execute(&mut **tx)
    .await?;
    Ok((lead, standard))
}

async fn read(State(app): State<App>, Extension(Operator(login)): Extension<Operator>) -> Api {
    let (cache, family_refresh) = sqlx::query_as::<_, (Value, Option<Value>)>(
            "SELECT jsonb_build_object('checked_at',codex_checked_at,'data',jsonb_build_object(
                'models',coalesce(codex_cache->'models','[]'::jsonb),
                'windows',coalesce((SELECT jsonb_agg(jsonb_build_object(
                    'provider',provider,'bucket',bucket,'minutes',nullif(minutes,0),
                    'used',used,'reset',reset_at,'checked_at',checked_at) ORDER BY provider,bucket,minutes)
                    FROM rate_windows WHERE login=$1),'[]'::jsonb))),family_receipt(operators)
             FROM operators WHERE login=$1",
        )
        .bind(&login).fetch_one(&app.db).await?;
    let recent = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('role',CASE WHEN u.step IN ('review','recheck','recheck2','liberties') OR u.route->>'seat'='REV' THEN 'REV' WHEN u.step IN ('plan','conclusion') THEN 'PLN' ELSE c.role END,
            'project',coalesce(p.name,'DevOps'),'step',coalesce(u.step,'lead'),
            'unit_title',CASE WHEN u.step LIKE 'unit%' THEN (
                SELECT item->>'title' FROM jsonb_array_elements(r.delivery->'units') AS units(item)
                WHERE 'unit'||(item->>'id')=u.step
            ) END,
            'workload',CASE WHEN u.step='liberties' THEN 'quick' WHEN u.step IN ('review','recheck','recheck2') OR u.route->>'seat'='REV' THEN r.delivery->>'workload' WHEN u.step IN ('plan','conclusion') THEN r.delivery->>'planner_workload' ELSE r.workload END,
            'provider',coalesce(u.route->>'provider',r.provider),
            'route_reason',CASE WHEN u.route IS NULL THEN r.route_reason ELSE u.route->>'reason' END,
            'requested_model',CASE WHEN u.route IS NULL THEN r.model ELSE u.route->>'model' END,
            'requested_effort',CASE WHEN u.route IS NULL THEN r.effort ELSE u.route->>'effort' END,
            'finished_at',r.finished_at,'usage',to_jsonb(u)-'run_id'-'step'-'part'-'route'-'calls')
         FROM runs r JOIN conversations c ON r.conversation_id=c.id
         LEFT JOIN projects p ON p.id=c.project_id
         LEFT JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         LEFT JOIN model_usage u ON u.run_id=r.id
         WHERE c.owner_login=$1 AND r.finished_at IS NOT NULL
           AND (m.login IS NOT NULL OR (c.project_id IS NULL AND c.role='OPS' AND c.owner_login=$2))
         ORDER BY r.finished_at DESC,u.recorded_at DESC LIMIT 10",
    )
    .bind(&login)
    .bind(crate::auth::LOCAL)
    .fetch_all(&app.db)
    .await?;
    let opencode = crate::connections::opencode(&app, &login).await;
    Ok(Json(
        json!({"cache":cache,"recent":recent,"opencode":opencode,"family_refresh":family_refresh}),
    ))
}

#[derive(Deserialize)]
struct Refresh {
    #[serde(default)]
    all: bool,
}

const USAGE_READ_FAILED: &str = "Couldn’t read usage limits. Previous readings are unchanged.";

async fn refresh(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    req: Option<Json<Refresh>>,
) -> Api {
    let home = crate::connections::profile(&app, &login)
        .await
        .map_err(|_| denied())?;
    let home = home.as_deref();
    // Keep the Codex-only CLI/API call and its error status.
    if !req.is_some_and(|Json(req)| req.all) {
        let (receipt, _, _) = refresh_codex(&app, &login, home).await?;
        app.private_changed_in(&login, What::about(About::Settings));
        return Ok(Json(json!({"ok":true,"family_refresh":receipt})));
    }

    let (codex, (claude, claude_issue)) = tokio::join!(
        async {
            if !catalog::codex_installed(&app) {
                return Ok((Value::Null, None, None));
            }
            refresh_codex(&app, &login, home)
                .await
                .map(|(receipt, list, issue)| (receipt, Some(list), issue))
        },
        async {
            let list = catalog::listing(&app, &login, "claude", true).await;
            let mut issue = list.refresh_issue().map(str::to_owned);
            if !list.disconnected()
                && let Err(e) = reserve::read_claude(&app, &login, home).await
            {
                issue = Some(match issue {
                    Some(models) => format!("{models} {}", e.1),
                    None => e.1,
                });
            }
            (list, issue)
        },
    );
    let (receipt, codex, codex_issue) = match codex {
        Ok(result) => result,
        Err(e) => (Value::Null, None, Some(e.1)),
    };
    let issues: Vec<_> = [("codex", codex_issue), ("claude", claude_issue)]
        .into_iter()
        .filter_map(|(provider, issue)| {
            issue.map(|message| json!({"provider":provider,"message":message}))
        })
        .collect();
    let mut available = json!({"now":catalog::now(),"claude":claude});
    if let Some(list) = codex {
        available["codex"] = json!(list);
    }
    // Let default leads keep their own refresh schedule: that scan also probes OpenCode.
    app.private_changed_in(&login, What::about(About::Settings));
    Ok(Json(
        json!({"ok":true,"family_refresh":receipt,"available":available,"issues":issues}),
    ))
}

async fn refresh_codex(
    app: &App,
    login: &str,
    home: Option<&std::path::Path>,
) -> Api<(Value, Listing, Option<String>)> {
    let snapshot = presets::families::snapshot(&app.db, login).await?;
    let (receipt, cache) = reserve::refresh(app, login, home, Some(&snapshot)).await?;
    let list = catalog::remember_codex(app, login, &cache);
    let mut issue = list.refresh_issue().map(str::to_owned);
    if cache["limits_failed"] == true {
        issue = Some(match issue {
            Some(models) => format!("{models} {USAGE_READ_FAILED}"),
            None => USAGE_READ_FAILED.into(),
        });
    }
    Ok((receipt, list, issue))
}

// Keep only allowlisted, typed fields from harness-level events. No tool output,
// transcript, token values, account identifiers or stderr reach this table.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Telemetry {
    model: Option<String>,
    effort: Option<String>,
    input: Option<i64>,
    cached: Option<i64>,
    output: Option<i64>,
    reasoning: Option<i64>,
    last_total: Option<i64>,
    peak_rss_kb: Option<i64>,
    cache_write: Option<i64>,
    /// None: nothing ran that could call a tool.
    pub(crate) calls: Option<crate::runner::Calls>,
    /// The turn's context readings, kept for the chat (`crate::compaction`).
    pub(crate) context: crate::compaction::Reading,
}

impl Telemetry {
    /// A turn of this model that brought no numbers.
    pub(crate) fn of(lead: &Lead) -> Self {
        Self {
            model: lead.model.clone(),
            effort: lead.effort.clone(),
            ..Self::default()
        }
    }

    /// The peak resident memory of the turn's processes, in KiB.
    pub(crate) fn peak_rss(&mut self, kb: Option<i64>) {
        self.peak_rss_kb = kb;
    }

    /// Count an earlier turn of the same step in with this one.
    pub(crate) fn after(&mut self, earlier: Telemetry) {
        for (total, more) in [
            (&mut self.input, earlier.input),
            (&mut self.cached, earlier.cached),
            (&mut self.output, earlier.output),
            (&mut self.reasoning, earlier.reasoning),
            (&mut self.cache_write, earlier.cache_write),
        ] {
            *total = total.map_or(more, |n| Some(n + more.unwrap_or(0)));
        }
        self.peak_rss_kb = self.peak_rss_kb.max(earlier.peak_rss_kb);
        if let Some(calls) = earlier.calls {
            self.calls.get_or_insert_default().add(calls);
        }
    }

    /// The model the harness reported for the turn.
    pub(crate) fn model(&self) -> Option<&str> {
        self.model.as_deref()
    }

    pub(crate) fn token_counts(&self) -> (Option<i64>, Option<i64>) {
        (self.input, self.output)
    }

    pub(crate) fn opencode(model: &str, usage: &Value) -> Self {
        let count = |key: &str| usage[key].as_i64().filter(|n| *n >= 0);
        Self {
            model: Some(model.to_owned()),
            input: count("inputTokens"),
            cached: count("cachedReadTokens"),
            output: count("outputTokens"),
            ..Self::default()
        }
    }

    pub fn codex_session(thread: &Value) -> Self {
        Self {
            model: thread["model"]
                .as_str()
                .filter(|s| model_id(s))
                .map(str::to_owned),
            effort: thread["reasoningEffort"]
                .as_str()
                .filter(|s| effort_level(s))
                .map(str::to_owned),
            ..Self::default()
        }
    }

    // A native turn can span many Responses requests. Sum the reported
    // increments, excluding repeated snapshots and previous native turns.
    pub fn codex_request(&mut self, usage: &Value) {
        let total = usage["total"]["totalTokens"].as_i64().filter(|n| *n >= 0);
        if total.is_some() && total == self.last_total {
            return;
        }
        self.last_total = total;
        let add = |value: &mut Option<i64>, key: &str| {
            if let Some(amount) = usage["last"][key].as_i64().filter(|n| *n >= 0) {
                *value = Some(value.unwrap_or_default().saturating_add(amount));
            }
        };
        add(&mut self.input, "inputTokens");
        add(&mut self.cached, "cachedInputTokens");
        add(&mut self.output, "outputTokens");
        add(&mut self.reasoning, "reasoningOutputTokens");
        add(&mut self.cache_write, "cacheWriteInputTokens");
    }
    /// `before` is what the session had used before this turn, by model;
    /// without it only the lead's own use counts. `lead` is its model.
    pub fn observe_claude(&mut self, event: &Value, before: Option<&Value>, lead: Option<&str>) {
        if event["type"] != "result" {
            return;
        }
        let sole_model = event["modelUsage"]
            .as_object()
            .filter(|m| m.len() == 1)
            .and_then(|m| m.keys().next())
            .map(String::as_str);
        self.model = event["model"]
            .as_str()
            .or(sole_model)
            .or(lead)
            .filter(|s| model_id(s))
            .map(str::to_owned);
        self.effort = event["effort"]
            .as_str()
            .filter(|s| claude_effort(s))
            .map(str::to_owned);
        let count = |key: &str| event["usage"][key].as_i64().filter(|n| *n >= 0);
        self.input = count("input_tokens");
        self.cached = count("cache_read_input_tokens");
        self.cache_write = count("cache_creation_input_tokens");
        self.output = count("output_tokens");
        // The lead and its sub-agents, over the whole session.
        if let (Some(before), Some(models)) = (before, event["modelUsage"].as_object())
            && !models.is_empty()
        {
            let sum = |usage: &Value, key: &str| -> i64 {
                (usage.as_object().into_iter().flatten())
                    .filter_map(|(_, model)| model[key].as_i64())
                    .sum()
            };
            for (total, key) in [
                (&mut self.input, "inputTokens"),
                (&mut self.cached, "cacheReadInputTokens"),
                (&mut self.cache_write, "cacheCreationInputTokens"),
                (&mut self.output, "outputTokens"),
            ] {
                *total = Some((sum(&event["modelUsage"], key) - sum(before, key)).max(0));
            }
        }
    }

    /// What a host-issued compaction spent, in this table's terms.
    pub(crate) fn compaction(usage: &Value) -> Self {
        let count = |key: &str| usage[key].as_i64().filter(|n| *n >= 0);
        Self {
            input: count("input"),
            cached: count("cached"),
            cache_write: count("cache_write"),
            output: count("output"),
            ..Self::default()
        }
    }

    /// Input, cache reads, cache writes and output, for the compaction record.
    pub(crate) fn spent(&self) -> [Option<i64>; 4] {
        [self.input, self.cached, self.cache_write, self.output]
    }
}

// After a turn's usage row: the chat's context reading, the model's window,
// the reply's size label and any compaction the harness made by itself. Only
// for a chat's own turn: the `lead` step with no route of its own.
macro_rules! context_sql {
    () => {
        "turn AS (
    SELECT r.id,r.conversation_id,r.provider,coalesce(r.model,'') AS model FROM runs r
    WHERE r.id=$1 AND r.live_drive IS NULL AND $8::text='lead' AND $9::jsonb IS NULL AND EXISTS(SELECT FROM usage)
), context AS (
    INSERT INTO chat_context(conversation_id,provider,model,context_tokens,cached_tokens,cache_write_tokens,
        context_window,measured_at,model_activity_at)
    SELECT conversation_id,provider,model,$12::bigint,$13::bigint,$14::bigint,$15::bigint,
        CASE WHEN $12::bigint IS NOT NULL THEN now() END,now() FROM turn
    ON CONFLICT (conversation_id) DO UPDATE SET provider=EXCLUDED.provider,model=EXCLUDED.model,
        context_tokens=EXCLUDED.context_tokens,cached_tokens=EXCLUDED.cached_tokens,
        cache_write_tokens=EXCLUDED.cache_write_tokens,measured_at=EXCLUDED.measured_at,
        model_activity_at=EXCLUDED.model_activity_at,
        context_window=coalesce(EXCLUDED.context_window,CASE WHEN chat_context.provider=EXCLUDED.provider
            AND chat_context.model=EXCLUDED.model THEN chat_context.context_window END)
    RETURNING 1
), windows AS (
    INSERT INTO context_windows(provider,model,context_window)
    SELECT provider,model,$15::bigint FROM turn WHERE $15::bigint IS NOT NULL
    ON CONFLICT (provider,model) DO UPDATE SET context_window=EXCLUDED.context_window,seen_at=now()
    RETURNING 1
), label AS (
    UPDATE runs SET context_stats=coalesce(context_stats,'{}'::jsonb)
        || jsonb_strip_nulls(jsonb_build_object('context_tokens',$12::bigint,'context_window',$15::bigint))
    WHERE id IN (SELECT id FROM turn) AND $12::bigint IS NOT NULL RETURNING 1
), harness AS (
    INSERT INTO chat_compactions(conversation_id,cause,status,provider,model,run_id,tokens_before,tokens_after,
        started_at,finished_at)
    SELECT t.conversation_id,'automatic','done',t.provider,t.model,t.id,c.before,c.after,now(),now()
    FROM turn t,jsonb_to_recordset($16::jsonb) AS c(before bigint,after bigint)
    RETURNING 1
) SELECT 1"
    };
}

fn context_binds<'q>(
    query: sqlx::query::Query<'q, Postgres, sqlx::postgres::PgArguments>,
    data: &'q Telemetry,
) -> sqlx::query::Query<'q, Postgres, sqlx::postgres::PgArguments> {
    let c = &data.context;
    query
        .bind(data.cache_write)
        .bind(c.context)
        .bind(c.cached)
        .bind(c.cache_write)
        .bind(c.window)
        .bind(sqlx::types::Json(&c.compactions))
}

pub async fn record(
    app: &App,
    id: Uuid,
    data: &Telemetry,
    step: &str,
    part: &str,
    route: Option<Value>,
) -> sqlx::Result<()> {
    record_in(&app.db, id, data, step, part, route).await
}

/// Server DevOps calls its lead once per step of a request: one usage row
/// for the turn, adding each step's tokens.
pub(crate) async fn record_more(app: &App, id: Uuid, data: &Telemetry) -> sqlx::Result<()> {
    let query = sqlx::query(concat!("WITH usage AS (INSERT INTO model_usage(run_id,model,effort,input_tokens,cached_input_tokens,output_tokens,reasoning_output_tokens,step,peak_rss_kb,cache_write_input_tokens,calls)
        VALUES($1,$2,$3,$4,$5,$6,$7,'lead',$10,$11,$17) ON CONFLICT (run_id,step,part) DO UPDATE SET
        input_tokens=CASE WHEN model_usage.input_tokens IS NULL AND EXCLUDED.input_tokens IS NULL THEN NULL
            ELSE coalesce(model_usage.input_tokens,0)+coalesce(EXCLUDED.input_tokens,0) END,
        cached_input_tokens=CASE WHEN model_usage.cached_input_tokens IS NULL AND EXCLUDED.cached_input_tokens IS NULL THEN NULL
            ELSE coalesce(model_usage.cached_input_tokens,0)+coalesce(EXCLUDED.cached_input_tokens,0) END,
        output_tokens=CASE WHEN model_usage.output_tokens IS NULL AND EXCLUDED.output_tokens IS NULL THEN NULL
            ELSE coalesce(model_usage.output_tokens,0)+coalesce(EXCLUDED.output_tokens,0) END,
        reasoning_output_tokens=CASE WHEN model_usage.reasoning_output_tokens IS NULL AND EXCLUDED.reasoning_output_tokens IS NULL THEN NULL
            ELSE coalesce(model_usage.reasoning_output_tokens,0)+coalesce(EXCLUDED.reasoning_output_tokens,0) END,
        cache_write_input_tokens=CASE WHEN model_usage.cache_write_input_tokens IS NULL AND EXCLUDED.cache_write_input_tokens IS NULL THEN NULL
            ELSE coalesce(model_usage.cache_write_input_tokens,0)+coalesce(EXCLUDED.cache_write_input_tokens,0) END,
        peak_rss_kb=greatest(model_usage.peak_rss_kb,EXCLUDED.peak_rss_kb),
        calls=add_calls(model_usage.calls,EXCLUDED.calls) RETURNING 1), ", context_sql!()))
        .bind(id).bind(&data.model).bind(&data.effort)
        .bind(data.input).bind(data.cached).bind(data.output).bind(data.reasoning)
        .bind("lead").bind(None::<Value>).bind(data.peak_rss_kb);
    context_binds(query, data)
        .bind(data.calls.map(sqlx::types::Json))
        .execute(&app.db)
        .await?;
    Ok(())
}

pub(crate) async fn record_in<'e>(
    db: impl sqlx::PgExecutor<'e>,
    id: Uuid,
    data: &Telemetry,
    step: &str,
    part: &str,
    route: Option<Value>,
) -> sqlx::Result<()> {
    let query = sqlx::query(concat!("WITH usage AS (INSERT INTO model_usage(run_id,model,effort,input_tokens,cached_input_tokens,output_tokens,reasoning_output_tokens,step,route,peak_rss_kb,cache_write_input_tokens,part,calls)
        VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$17,$18) ON CONFLICT (run_id,step,part) DO NOTHING RETURNING 1), ", context_sql!()))
        .bind(id).bind(&data.model).bind(&data.effort)
        .bind(data.input).bind(data.cached).bind(data.output).bind(data.reasoning).bind(step).bind(route)
        .bind(data.peak_rss_kb);
    context_binds(query, data)
        .bind(part)
        .bind(data.calls.map(sqlx::types::Json))
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn host() -> Lead {
        Lead {
            provider: "codex".into(),
            model: Some("host".into()),
            effort: Some("high".into()),
        }
    }

    fn selection(value: Value) -> Selection {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn explicit_choices_stay_within_the_selected_provider() {
        let preset = Lead {
            provider: "codex".into(),
            model: Some("personal".into()),
            effort: None,
        };
        let custom =
            selection(json!({"workload":"big","provider":"claude","expected_provider":"claude"}));
        let lead = resolve(host(), Some(preset), Some(&custom)).ok().unwrap();
        assert_eq!(lead.provider, "claude");
        assert_eq!((lead.model, lead.effort), (None, None));
        let saved = Lead {
            provider: "claude".into(),
            model: Some("personal".into()),
            effort: Some("max".into()),
        };
        let back = selection(json!({"workload":"quick","provider":"codex","effort":"medium"}));
        let lead = resolve(host(), Some(saved), Some(&back)).ok().unwrap();
        assert_eq!(lead.model.as_deref(), Some("host"));
        assert_eq!(lead.effort.as_deref(), Some("medium"));
    }

    #[test]
    fn preset_inherits_host_and_rejects_stale_provider() {
        let preset = Lead {
            provider: "codex".into(),
            model: Some("personal".into()),
            effort: None,
        };
        let normal = selection(json!({"workload":"question"}));
        let lead = resolve(host(), Some(preset), Some(&normal)).ok().unwrap();
        assert_eq!(lead.model.as_deref(), Some("personal"));
        assert_eq!(lead.effort.as_deref(), Some("high"));
        let stale = selection(json!({"workload":"medium","expected_provider":"claude"}));
        assert!(resolve(host(), None, Some(&stale)).is_err());
        let unsupported =
            selection(json!({"workload":"quick","provider":"claude","effort":"minimal"}));
        assert!(resolve(host(), None, Some(&unsupported)).is_err());
    }

    #[test]
    fn manual_opencode_requires_its_own_model_and_observed_usage() {
        let preset = Lead {
            provider: "opencode".into(),
            model: Some("demo/model".into()),
            effort: Some("high".into()),
        };
        let other = selection(json!({"workload":"big","provider":"opencode","model":"demo/two"}));
        let lead = resolve(host(), Some(preset.clone()), Some(&other))
            .ok()
            .unwrap();
        assert_eq!(lead.effort, None, "a level belongs to its model");
        let missing = selection(json!({"workload":"big","provider":"opencode"}));
        assert!(resolve(host(), Some(preset.clone()), Some(&missing)).is_err());
        let saved = selection(json!({"workload":"big"}));
        let lead = resolve(host(), Some(preset), Some(&saved)).ok().unwrap();
        assert_eq!(lead.model.as_deref(), Some("demo/model"));
        assert_eq!(lead.effort.as_deref(), Some("high"));
        let t = Telemetry::opencode(
            "demo/model",
            &json!({
                "inputTokens":-2, "outputTokens":0, "totalTokens":128, "effort":"high"
            }),
        );
        assert_eq!((t.input, t.output, t.effort), (None, Some(0), None));
        let t = Telemetry::opencode(
            "demo/model",
            &json!({"inputTokens":857, "outputTokens":716, "totalTokens":10021, "cachedReadTokens":8448}),
        );
        assert_eq!(
            (t.input, t.cached, t.output),
            (Some(857), Some(8448), Some(716))
        );
        let t = Telemetry::opencode(
            "demo/model",
            &json!({"inputTokens":1, "cachedReadTokens":-1}),
        );
        assert_eq!((t.input, t.cached, t.output), (Some(1), None, None));
    }

    #[test]
    fn claude_counts_the_lead_and_its_sub_agents_of_this_turn() {
        let mut t = Telemetry::default();
        t.observe_claude(
            &json!({"type":"result","modelUsage":{"first":{},"second":{}},
            "usage":{"input_tokens":100,"cache_read_input_tokens":9,"output_tokens":16}}),
            None,
            None,
        );
        assert_eq!(
            (t.input, t.cached, t.output, t.model.take()),
            (Some(100), Some(9), Some(16), None)
        );
        // `modelUsage` runs over the whole session: earlier turns are taken off.
        let used = |input: i64, output: i64| json!({"inputTokens":input,"outputTokens":output,"cacheReadInputTokens":input});
        t.observe_claude(
            &json!({"type":"result","modelUsage":{"claude-opus-5-6":used(900, 90),"claude-haiku-5-5":used(50, 5)},
            "usage":{"input_tokens":100,"output_tokens":16}}),
            Some(&json!({"claude-opus-5-6":used(700, 70)})),
            Some("claude-opus-5-6"),
        );
        assert_eq!(
            (t.input, t.cached, t.output, t.model.as_deref()),
            (Some(250), Some(250), Some(25), Some("claude-opus-5-6"))
        );
    }

    #[test]
    fn only_observed_fields_are_recorded() {
        let mut t =
            Telemetry::codex_session(&json!({"model":"unexpected text","reasoningEffort":"high"}));
        let increment = json!({"total":{"totalTokens":1123},"last":{"inputTokens":30,"outputTokens":0,"cachedInputTokens":-1}});
        t.codex_request(&increment);
        t.codex_request(&increment);
        assert_eq!(t.effort.as_deref(), Some("high"));
        assert_eq!(
            (t.input, t.cached, t.output, t.model),
            (Some(30), None, Some(0), None)
        );
    }
    #[test]
    fn validates_lead_selections() {
        for invalid in ["", "--help", "effort=high", "a b", "a\n"] {
            assert!(!model_id(invalid));
        }
        assert!(model_id("provider/model-v1.2"));
        assert!(!effort_level("other"));
    }
}
