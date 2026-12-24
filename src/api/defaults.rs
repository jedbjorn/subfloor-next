//! Saved intent for a person's next explicit Build or Team sprint.
//! A browser submits the choices it showed. The local CLI can instead ask
//! to use current settings. Both become ordinary checked Turn assignments.
//! Each part of the delivery defaults is the project's own, else the
//! person's global one, else the suggested one.
use super::{Actor, Api, App, LOCAL, Operator, Postgres, Transaction, Turn, Uuid, bad, conflict};
use crate::{helpers::Choice, models::Selection, server_defaults::Source};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, types::Json as DbJson};
use std::collections::BTreeMap;

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    review: bool,
    repairs: u8,
    live_drive: bool,
    max_units: u8,
    helpers: Vec<String>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            review: false,
            repairs: 0,
            live_drive: false,
            max_units: 1,
            helpers: vec![],
        }
    }
}

impl Policy {
    fn sprint() -> Self {
        Self {
            review: true,
            repairs: 1,
            ..Self::default()
        }
    }

    fn validate(&self, sprint: bool) -> Api<()> {
        crate::delivery::repair_limit(Some(self.repairs))?;
        if !self.review && (self.repairs > 0 || self.live_drive) {
            return Err(bad("Choose Quality for Live drive or automatic repair."));
        }
        if sprint {
            if !self.review
                || !(1..=crate::delivery::MAX_UNITS).contains(&self.max_units)
                || !self.helpers.is_empty()
            {
                return Err(bad(
                    "Save a planned, reviewed sprint with one to ten DEV units and no mixed helpers.",
                ));
            }
        } else if self.max_units != 1
            || self.helpers.len() > 3
            || self
                .helpers
                .iter()
                .any(|w| !matches!(w.as_str(), "quick" | "medium" | "big"))
        {
            return Err(bad(
                "Save one DEV unit and up to three helper workloads for a Build.",
            ));
        }
        Ok(())
    }

    fn matches(&self, turn: &Turn) -> bool {
        self.review == turn.reviewer.is_some()
            // A sprint names PLN. A reviewed Build may, as a mini-sprint.
            && (turn.planner.is_some() || turn.kind != "sprint")
            && self.review.then_some(self.repairs) == turn.repairs
            && self.live_drive == turn.live_drive
            && self.max_units == turn.max_units.unwrap_or(1)
            && !turn.wake_on_jobs
            && self
                .helpers
                .iter()
                .eq(turn.mixed_helpers.iter().flatten().map(|c| &c.workload))
    }
}

/// The parts a project, or a person for all projects, sets. A part left out
/// follows the next.
#[derive(Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Own {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quick: Option<Policy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    medium: Option<Policy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    big: Option<Policy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sprint: Option<Policy>,
    /// Review rounds without approval before you are asked to continue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_rounds: Option<u8>,
}

impl Own {
    fn validate(&self) -> Api<()> {
        if self.review_rounds.is_some_and(|n| !(1..=20).contains(&n)) {
            return Err(bad("Ask after 1 to 20 review rounds."));
        }
        if let Some(policy) = &self.sprint {
            policy.validate(true)?;
        }
        for (_, policy) in self.builds() {
            policy.validate(false)?;
        }
        Ok(())
    }

    fn builds(&self) -> impl Iterator<Item = (&'static str, &Policy)> {
        [
            ("quick", &self.quick),
            ("medium", &self.medium),
            ("big", &self.big),
        ]
        .into_iter()
        .filter_map(|(slot, policy)| Some((slot, policy.as_ref()?)))
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
struct Sources {
    quick: Source,
    medium: Source,
    big: Source,
    sprint: Source,
    review_rounds: Source,
}

/// What applies, and where each part comes from. Without a sprint default a
/// sprint is one reviewed DEV unit with automatic repair (`Policy::sprint`).
#[derive(Deserialize, Serialize, PartialEq)]
pub(super) struct Policies {
    quick: Policy,
    medium: Policy,
    big: Policy,
    #[serde(deserialize_with = "Option::deserialize")]
    sprint: Option<Policy>,
    review_rounds: u8,
    sources: Sources,
}

impl Policies {
    fn resolve(project: Own, global: Own) -> Self {
        fn part<T>(project: Option<T>, global: Option<T>) -> (Option<T>, Source) {
            match (project, global) {
                (Some(value), _) => (Some(value), Source::Project),
                (None, Some(value)) => (Some(value), Source::Global),
                (None, None) => (None, Source::Suggested),
            }
        }
        let (quick, quick_from) = part(project.quick, global.quick);
        let (medium, medium_from) = part(project.medium, global.medium);
        let (big, big_from) = part(project.big, global.big);
        let (sprint, sprint_from) = part(project.sprint, global.sprint);
        let (rounds, rounds_from) = part(project.review_rounds, global.review_rounds);
        Self {
            quick: quick.unwrap_or_default(),
            medium: medium.unwrap_or_default(),
            big: big.unwrap_or_default(),
            sprint,
            review_rounds: rounds.unwrap_or(crate::delivery::escalation::REVIEW_ROUNDS),
            sources: Sources {
                quick: quick_from,
                medium: medium_from,
                big: big_from,
                sprint: sprint_from,
                review_rounds: rounds_from,
            },
        }
    }

    fn build(&self, workload: &str) -> Option<&Policy> {
        match workload {
            "quick" => Some(&self.quick),
            "medium" => Some(&self.medium),
            "big" => Some(&self.big),
            _ => None,
        }
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
pub(crate) struct Defaults {
    grant: Uuid,
    #[serde(flatten)]
    policies: Policies,
}

impl Defaults {
    pub(crate) fn review_rounds(&self) -> u8 {
        self.policies.review_rounds
    }
}

/// The person's grant in this project, and what they set for it and for all
/// projects.
async fn stored(db: impl PgExecutor<'_>, project: Uuid, login: &str) -> Api<(Uuid, Own, Own)> {
    let (grant, own, global) =
        sqlx::query_as::<_, (Uuid, Option<DbJson<Own>>, Option<DbJson<Own>>)>(
            "SELECT m.grant_id,d.policies,g.policies FROM members m
             LEFT JOIN delivery_defaults d USING(project_id,login)
             LEFT JOIN global_delivery_defaults g ON g.login=m.login
             WHERE m.project_id=$1 AND m.login=$2",
        )
        .bind(project)
        .bind(login)
        .fetch_one(db)
        .await?;
    Ok((
        grant,
        own.map(|p| p.0).unwrap_or_default(),
        global.map(|p| p.0).unwrap_or_default(),
    ))
}

pub(crate) async fn current(db: impl PgExecutor<'_>, project: Uuid, login: &str) -> Api<Defaults> {
    let (grant, own, global) = stored(db, project, login).await?;
    Ok(Defaults {
        grant,
        policies: Policies::resolve(own, global),
    })
}

async fn global_own(db: impl PgExecutor<'_>, login: &str) -> sqlx::Result<Own> {
    let own = sqlx::query_scalar::<_, DbJson<Own>>(
        "SELECT policies FROM global_delivery_defaults WHERE login=$1",
    )
    .bind(login)
    .fetch_optional(db)
    .await?;
    Ok(own.map(|p| p.0).unwrap_or_default())
}

/// What a project without its own gets.
pub(super) async fn global(db: impl PgExecutor<'_>, login: &str) -> Api<Policies> {
    let own = global_own(db, login).await?;
    Ok(Policies::resolve(Own::default(), own))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    project: Uuid,
    user: String,
    expected: Defaults,
    defaults: Own,
}

fn account(app: &App, login: &str) -> String {
    if login == LOCAL {
        app.access().owner
    } else {
        login.into()
    }
}

/// A newly chosen mixed helper needs a saved DEV preset where it will run:
/// the project's effective ones, or without a project the global ones.
async fn saved_helpers(
    tx: &mut Transaction<'_, Postgres>,
    next: &Own,
    old: &Policies,
    project: Option<Uuid>,
    login: &str,
) -> Api<()> {
    for (slot, policy) in next.builds() {
        if policy.helpers.is_empty()
            || old
                .build(slot)
                .is_some_and(|o| o.helpers == policy.helpers)
        {
            continue;
        }
        let count = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM (
                SELECT workload FROM effective_presets WHERE project_id=$1 AND login=$2 AND role='DEV'
                UNION ALL
                SELECT workload FROM global_presets WHERE $1::uuid IS NULL AND login=$2 AND role='DEV'
             ) p WHERE workload=ANY($3)",
        )
        .bind(project)
        .bind(login)
        .bind(&policy.helpers)
        .fetch_one(&mut **tx)
        .await?;
        if count != policy.helpers.len() as i64 {
            return Err(bad("Choose distinct saved DEV helper presets."));
        }
    }
    Ok(())
}

pub(crate) async fn save(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(project): Path<Uuid>,
    Json(edit): Json<Edit>,
) -> Api {
    let mut tx = app.db.begin().await?;
    // Same lock as model preset writes, conflicting with launch admission
    // even if neither settings table has a row for this member yet.
    sqlx::query("SELECT 1 FROM members WHERE project_id=$1 AND login=$2 FOR NO KEY UPDATE")
        .bind(project)
        .bind(&login)
        .fetch_one(&mut *tx)
        .await?;
    let (grant, own, global) = stored(&mut *tx, project, &login).await?;
    if project != edit.project
        || account(&app, &login) != edit.user
        || grant != edit.expected.grant
    {
        return Err(conflict(
            "Your project or account changed. Reopen delivery defaults.",
        ));
    }
    if own == edit.defaults {
        return super::ok();
    }
    let saved = Policies::resolve(own, global);
    if saved != edit.expected.policies {
        return Err(conflict(
            "Delivery defaults changed. Review the current choices before saving.",
        ));
    }
    edit.defaults.validate()?;
    saved_helpers(&mut tx, &edit.defaults, &saved, Some(project), &login).await?;
    if edit.defaults == Own::default() {
        sqlx::query("DELETE FROM delivery_defaults WHERE project_id=$1 AND login=$2")
            .bind(project)
            .bind(&login)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO delivery_defaults(project_id,login,policies) VALUES($1,$2,$3)
             ON CONFLICT (project_id,login) DO UPDATE SET policies=excluded.policies",
        )
        .bind(project)
        .bind(&login)
        .bind(DbJson(&edit.defaults))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    app.private_changed(&login);
    super::ok()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GlobalEdit {
    user: String,
    expected: Policies,
    defaults: Own,
}

/// The person's delivery defaults for every project without its own.
pub(crate) async fn save_global(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Json(edit): Json<GlobalEdit>,
) -> Api {
    if account(&app, &login) != edit.user {
        return Err(conflict("Your account changed. Reopen delivery defaults."));
    }
    let mut tx = app.db.begin().await?;
    let own = global_own(&mut *tx, &login).await?;
    if own == edit.defaults {
        return super::ok();
    }
    let saved = Policies::resolve(Own::default(), own);
    if saved != edit.expected {
        return Err(conflict(
            "Delivery defaults changed. Review the current choices before saving.",
        ));
    }
    edit.defaults.validate()?;
    saved_helpers(&mut tx, &edit.defaults, &saved, None, &login).await?;
    if edit.defaults == Own::default() {
        sqlx::query("DELETE FROM global_delivery_defaults WHERE login=$1")
            .bind(&login)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO global_delivery_defaults(login,policies) VALUES($1,$2)
             ON CONFLICT (login) DO UPDATE SET policies=excluded.policies",
        )
        .bind(&login)
        .bind(DbJson(&edit.defaults))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    app.private_changed(&login);
    super::ok()
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Preview {
    project: Uuid,
    user: String,
    grant: Uuid,
    #[serde(deserialize_with = "Option::deserialize")]
    expected: Option<Policy>,
    #[serde(default, rename = "override")]
    customized: bool,
    pub(super) from_run: Option<Uuid>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Launch {
    Preview(Preview),
    Cli {
        use_current: bool,
        drive: Option<bool>,
        /// The preset or model the person named for a seat of a sprint.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        seats: BTreeMap<String, String>,
    },
}

impl Launch {
    // The request receipt is already reserved and project and membership
    // are locked. Never reconstruct choices on a retry.
    pub(super) async fn prepare(
        &self,
        app: &App,
        tx: &mut Transaction<'_, Postgres>,
        project: Uuid,
        login: &str,
        turn: &mut Turn,
    ) -> Api<()> {
        if turn.request_id.is_none_or(|id| id.is_nil())
            || turn.role.is_none()
            || (turn.kind != "ask" && turn.role.as_deref() != Some("DEV"))
            || turn.setup
            || turn.maintenance_base.is_some()
            || turn.spec_review.is_some()
            || turn.stream_split.is_some()
        {
            return Err(bad(
                "Use delivery choices on an ordinary chat or new assignment.",
            ));
        }
        let lead = turn
            .selection
            .as_ref()
            .ok_or_else(|| bad("Choose a workload."))?;
        let defaults = current(&mut **tx, project, login).await?;
        let policy = match turn.kind.as_str() {
            "build" => defaults.policies.build(&lead.workload),
            "sprint" => defaults.policies.sprint.as_ref(),
            "ask" => None,
            _ => return Err(bad("Select Ask, Build or Sprint.")),
        };
        match self {
            Self::Preview(view) => {
                if project != view.project
                    || defaults.grant != view.grant
                    || account(app, login) != view.user
                {
                    return Err(conflict(
                        "Your project or account changed. Review the current choices.",
                    ));
                }
                if turn.conversation_id.is_some() != view.from_run.is_some()
                    || (turn.kind != "ask" && turn.expected_environment_revision.is_none())
                    || [Some(lead), turn.reviewer.as_ref(), turn.planner.as_ref()]
                        .into_iter()
                        .flatten()
                        .any(|s| !s.has_preview())
                    || turn.reviewer.is_some() != turn.repairs.is_some()
                {
                    return Err(bad(
                        "Check the chat, dev target, repair budget and selected models before sending.",
                    ));
                }
                if view.expected.as_ref() != policy {
                    return Err(conflict(
                        "Your delivery defaults changed. Review them before sending again.",
                    ));
                }
                crate::delivery::repair_limit(turn.repairs)?;
                if !view.customized && turn.kind != "ask" {
                    let initial = if turn.kind == "sprint" {
                        Policy::sprint()
                    } else {
                        Policy::default()
                    };
                    if !policy.unwrap_or(&initial).matches(turn) {
                        return Err(bad(
                            "Follow the saved delivery choices or apply a one-off change.",
                        ));
                    }
                }
            }
            Self::Cli {
                use_current,
                drive,
                seats,
            } => {
                if !use_current
                    || turn.conversation_id.is_some()
                    || turn.kind == "ask"
                    || turn.live_drive
                    || turn.repairs.is_some()
                    || turn.max_units.is_some()
                    || turn.mixed_helpers.is_some()
                    || turn.wake_on_jobs
                    || (turn.kind == "build"
                        && (!seats.is_empty()
                            || turn.reviewer.is_some()
                            || turn.planner.is_some()
                            || drive.is_some()
                            || policy.is_none()))
                {
                    return Err(bad(
                        "Use sf build or sf sprint for a new assignment with current defaults.",
                    ));
                }
                let initial = Policy::sprint();
                let policy = policy.unwrap_or(&initial);
                if policy.review {
                    turn.reviewer
                        .get_or_insert_with(|| Selection::preset(&lead.workload));
                    turn.live_drive = drive.unwrap_or(policy.live_drive);
                    turn.repairs = Some(policy.repairs);
                }
                for (role, text) in seats {
                    let seat = match role.as_str() {
                        "PLN" => &mut turn.planner,
                        "DEV" => &mut turn.selection,
                        "REV" => &mut turn.reviewer,
                        _ => return Err(bad("Name a model for PLN, DEV or REV.")),
                    };
                    let named = crate::models::named::resolve(app, login, project, text)
                        .await
                        .map_err(|why| bad(&format!("{role}: {why}")))?;
                    *seat = Some(if named.workload.is_empty() {
                        named.sized(seat.as_ref().map_or("big", |s| &s.workload))
                    } else {
                        named
                    });
                }
                turn.max_units = Some(policy.max_units);
                if !policy.helpers.is_empty() {
                    let mut choices = Vec::new();
                    for workload in &policy.helpers {
                        choices.push(Choice::current(app, tx, project, login, workload).await?);
                    }
                    turn.mixed_helpers = Some(choices);
                }
            }
        }
        Ok(())
    }
}
