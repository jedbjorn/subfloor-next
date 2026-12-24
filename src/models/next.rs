//! Which model the next turn would run on, for every place that names it.
//! The walk is the one a starting turn takes (`reserve::walk`), over what
//! the host already knows: it starts nothing, holds nothing and asks no
//! provider. A turn that starts reads again and may find something newer.
//! Opening a chat has old readings taken again in the background (`fresh`).
use super::{
    Lead, Policy, catalog, defaults, fresh,
    reserve::{self, Look, Reading, Why},
};
use crate::{Api, App, auth::Operator, bad, connections, denied, harness_updates};
use axum::{
    Json,
    extract::{Extension, Query, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// What the host knows about one person's sign-ins and usage.
pub(super) struct Known {
    home: Option<PathBuf>,
    codex: (bool, Vec<Reading>),
    claude: (bool, Vec<Reading>),
    reserve: i32,
}

impl Known {
    async fn read(app: &App, login: &str) -> Api<Self> {
        let home = connections::profile_path(&app.db, &app.cfg, login)
            .await
            .map_err(|_| denied())?;
        Ok(Self {
            home,
            codex: (
                harness_updates::ready(app, "codex").await,
                reserve::readings(app, login, "codex").await?,
            ),
            claude: (
                harness_updates::ready(app, "claude").await,
                reserve::readings(app, login, "claude").await?,
            ),
            reserve: reserve::percent(app).await?,
        })
    }

    pub(super) fn at(&self) -> f64 {
        f64::from(self.reserve)
    }

    pub(super) fn readings(&self, lead: &Lead) -> &[Reading] {
        match lead.provider.as_str() {
            "codex" => &self.codex.1,
            "claude" => &self.claude.1,
            _ => &[],
        }
    }

    /// As the last check of its sign-in and the last list read say. One that
    /// was never checked is taken to work.
    pub(super) async fn ready(&self, app: &App, login: &str, lead: &Lead, standard: bool) -> bool {
        let (provider, installed) = match lead.provider.as_str() {
            "codex" => ("codex", self.codex.0),
            "claude" => ("claude", self.claude.0),
            // A key serves it: read from the vault's own list.
            _ => return defaults::reachable(app, login, None, lead).await,
        };
        installed
            && self.last(provider).is_none_or(|s| s == "connected")
            && (!standard
                || catalog::known(login, provider).is_none_or(|l| defaults::listed(&l, lead)))
    }

    fn last(&self, provider: &str) -> Option<&'static str> {
        connections::last_status(provider, self.home.as_deref())
    }

    fn describe(&self, lead: &Lead, why: Why) -> Value {
        let mut row = json!({"provider":lead.provider,"model":lead.model,"effort":lead.effort,
        "why":match why {
            Why::Unready if self.last(&lead.provider) == Some("disconnected") => "signed_out",
            Why::Unready => "unavailable",
            Why::Full => "full",
            Why::Unread => "unread",
        }});
        if why == Why::Full
            && let Some(full) = reserve::full(lead, self.readings(lead), self.at())
        {
            row["used"] = json!(full.used);
            row["until"] = json!(full.until);
        }
        row
    }

    /// Seconds until time alone can change the answer.
    fn again(&self, choice: &Choice) -> Option<i64> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let full = choice
            .passed
            .iter()
            .filter(|(_, why)| *why == Why::Full)
            .filter_map(|(lead, _)| {
                let readings = self.readings(lead);
                match reserve::full(lead, readings, self.at())?.until {
                    Some(until) => Some(until - now),
                    None => reserve::current_for(lead, readings),
                }
            });
        // A fallback that needs a current reading loses it with time. A
        // starting turn reads Codex again by itself.
        let chosen = choice
            .lead
            .iter()
            .filter(|lead| choice.needs_reading && lead.provider == "claude")
            .filter_map(|lead| reserve::current_for(lead, self.readings(lead)));
        full.chain(chosen).min().map(|s| s.max(0) + 1)
    }
}

/// One answer: the lead that runs, and those passed over before it.
struct Choice {
    lead: Option<Lead>,
    passed: Vec<(Lead, Why)>,
    needs_reading: bool,
    stopped: Option<String>,
}

/// A lead and what stands behind it, as a launch would send them.
#[derive(Deserialize)]
pub(super) struct Asked {
    primary: Lead,
    fallback: Option<super::Fallback>,
}

async fn choose(app: &App, login: &str, known: &Known, asked: Asked) -> Api<Choice> {
    let Some(fallback) = asked.fallback else {
        // Nothing stands behind it: it runs, or it is what keeps the turn
        // from running. The reserve holds no work that has no fallback.
        let lead = asked.primary;
        let why = if !known.ready(app, login, &lead, false).await {
            Some(Why::Unready)
        } else {
            reserve::full(&lead, known.readings(&lead), known.at())
                .filter(|full| full.used >= 100.)
                .map(|_| Why::Full)
        };
        return Ok(Choice {
            passed: why.map(|why| (lead.clone(), why)).into_iter().collect(),
            lead: Some(lead),
            needs_reading: false,
            stopped: None,
        });
    };
    let policy = Policy {
        primary: asked.primary,
        fallback,
    };
    let walk = reserve::walk(app, login, &policy, Look::Known(known)).await?;
    Ok(Choice {
        needs_reading: walk
            .chosen
            .as_ref()
            .is_some_and(|l| !walk.passed.is_empty() && !reserve::unread(l, &policy.fallback)),
        stopped: walk
            .chosen
            .is_none()
            .then(|| reserve::stopped(&walk, policy.fallback.standard, known.reserve)),
        lead: walk.chosen,
        passed: walk.passed,
    })
}

#[derive(Deserialize)]
pub(super) struct Question {
    /// A JSON list of `Asked`.
    leads: String,
    /// Someone just opened this: take old readings again.
    #[serde(default)]
    fresh: bool,
}

pub(super) async fn read(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Query(question): Query<Question>,
) -> Api {
    let asked: Vec<Asked> =
        serde_json::from_str(&question.leads).map_err(|_| bad("Name the models to ask about."))?;
    if asked.len() > 64
        || asked
            .iter()
            .any(|a| a.fallback.as_ref().is_some_and(|f| f.more.len() > 16))
    {
        return Err(bad("Ask about fewer models at once."));
    }
    let named: Vec<&Lead> = asked
        .iter()
        .flat_map(|a| std::iter::once(&a.primary).chain(a.fallback.iter().flat_map(|f| f.leads())))
        .collect();
    for provider in ["codex", "claude"] {
        if question.fresh && named.iter().any(|lead| lead.provider == provider) {
            fresh::want(&app, &login, provider).await?;
        }
    }
    let known = Known::read(&app, &login).await?;
    let mut answers = Vec::new();
    for one in asked {
        let choice = choose(&app, &login, &known, one).await?;
        let passed: Vec<_> = choice
            .passed
            .iter()
            .map(|(lead, why)| known.describe(lead, *why))
            .collect();
        answers.push(
            json!({"lead":choice.lead,"passed":passed,"stopped":choice.stopped,
            "again":known.again(&choice)}),
        );
    }
    Ok(Json(json!(answers)))
}
