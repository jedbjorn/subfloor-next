//! Manual preset edits and an atomic, insert-only fill of the missing choices.
use super::{Fallback, validate_lead, validate_workload};
use crate::{
    Api, App,
    auth::{LOCAL, Operator},
    bad, conflict,
};
use axum::{
    Json,
    extract::{Extension, Path, State},
};
use serde::Deserialize;
use serde_json::json;
use sqlx::{Postgres, Transaction, types::Json as DbJson};
use uuid::Uuid;

pub(super) mod families;

#[derive(Deserialize, PartialEq, sqlx::FromRow)]
struct Preset {
    role: String,
    workload: String,
    #[serde(default = "codex")]
    provider: String,
    model: Option<String>,
    effort: Option<String>,
    fallback: Option<DbJson<Fallback>>,
}

#[derive(Deserialize, PartialEq, sqlx::FromRow)]
struct Saved {
    #[serde(flatten)]
    #[sqlx(flatten)]
    preset: Preset,
    #[serde(default)]
    follow_latest: bool,
}

fn codex() -> String {
    "codex".into()
}

impl Preset {
    fn validate(&self) -> Api<()> {
        if !matches!(self.role.as_str(), "DEV" | "ADM" | "REV" | "PLN") {
            return Err(bad("Unknown role."));
        }
        validate_workload(&self.workload)?;
        validate_lead(
            &self.provider,
            self.model.as_deref(),
            self.effort.as_deref(),
        )?;
        if let Some(choice) = &self.fallback {
            let alt = &choice.lead;
            if choice.standard || !choice.more.is_empty() {
                return Err(bad("A preset takes one fallback."));
            }
            if self.provider == "opencode" || alt.provider == "opencode" {
                return Err(bad("OpenCode cannot participate in automatic fallback."));
            }
            validate_lead(&alt.provider, alt.model.as_deref(), alt.effort.as_deref())?;
            if alt.provider == self.provider {
                return Err(bad("Choose a fallback with a separate provider allowance."));
            }
        }
        Ok(())
    }

    /// Codex with nothing chosen: the host default.
    fn open(&self) -> bool {
        self.provider == "codex"
            && self.model.is_none()
            && self.effort.is_none()
            && self.fallback.is_none()
    }

    async fn insert(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        project: Uuid,
        login: &str,
        follow_latest: bool,
    ) -> Api<()> {
        sqlx::query("INSERT INTO model_presets(project_id,login,role,workload,model,effort,provider,fallback,follow_revision)
            VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)")
            .bind(project).bind(login).bind(&self.role).bind(&self.workload)
            .bind(&self.model).bind(&self.effort).bind(&self.provider).bind(&self.fallback)
            .bind(follow_latest.then(Uuid::new_v4))
            .execute(&mut **tx).await?;
        Ok(())
    }
}

#[derive(Deserialize)]
struct Preview {
    project: Uuid,
    user: String,
    presets: Vec<Saved>,
}

// Lock the member even for an empty set. All writers take this lock before
// comparing a preview, so a concurrent insert, reset or removal cannot slip in.
async fn begin(
    app: &App,
    project: Uuid,
    login: &str,
    preview: Option<&Preview>,
) -> Api<Transaction<'static, Postgres>> {
    let mut tx = app.db.begin().await?;
    sqlx::query("SELECT 1 FROM members WHERE project_id=$1 AND login=$2 FOR NO KEY UPDATE")
        .bind(project)
        .bind(login)
        .fetch_one(&mut *tx)
        .await?;
    if let Some(view) = preview {
        let user = if login == LOCAL {
            app.access().owner
        } else {
            login.into()
        };
        if view.project != project || view.user != user {
            return Err(conflict(
                "Your project or account changed. Reopen Model presets.",
            ));
        }
    }
    Ok(tx)
}

async fn current(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    login: &str,
) -> Api<Vec<Saved>> {
    Ok(sqlx::query_as(
        "SELECT role,workload,provider,model,effort,fallback,follow_revision IS NOT NULL AS follow_latest FROM model_presets
                       WHERE project_id=$1 AND login=$2 ORDER BY role, workload",
    )
    .bind(project)
    .bind(login)
    .fetch_all(&mut **tx)
    .await?)
}

#[derive(Deserialize)]
pub(super) struct Edit {
    #[serde(flatten)]
    preset: Preset,
    follow_latest: Option<bool>,
    /// Drop the saved preset: the role goes back to its default models.
    #[serde(default)]
    reset: bool,
    // Older clients can still save a single preset without a snapshot.
    preview: Option<Preview>,
}

pub(super) async fn save(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Json(Edit {
        preset,
        follow_latest,
        reset,
        preview,
    }): Json<Edit>,
) -> Api {
    let mut tx = begin(&app, project, &login, preview.as_ref()).await?;
    preset.validate()?;
    if preset.provider == "opencode" {
        super::check_opencode(&app, &login, preset.model.as_deref()).await?;
    }
    let rows = current(&mut tx, project, &login).await?;
    let slot = |p: &&Saved| p.preset.role == preset.role && p.preset.workload == preset.workload;
    let stored = rows.iter().find(slot);
    // Older editors may echo the preview but omit the new checkbox.
    // Preserve enrollment only on the same concrete model in the same slot.
    let follow = follow_latest.unwrap_or_else(|| {
        stored.is_some_and(|p| p.follow_latest && p.preset.follows_same_model(&preset))
    });
    if follow && !preset.can_follow() {
        return Err(bad(
            "Choose a numbered Codex Astra, Sol or Luna release and an explicit effort to follow updates.",
        ));
    }
    // Keep old clients working for static choices. An enrollment or change
    // to a followed choice needs the concrete version the operator saw.
    let stale = match preview {
        Some(view) => stored != view.presets.iter().find(slot),
        None => follow || stored.is_some_and(|p| p.follow_latest),
    };
    if stale {
        return Err(conflict(
            "This preset changed. Reopen the editor to review it.",
        ));
    }
    // Where the host default is every role's default, choosing it is a reset.
    let reset = reset || (preset.open() && !app.cfg.role_defaults());
    if !reset && stored.is_some_and(|p| p.preset == preset) {
        sqlx::query(
            "UPDATE model_presets SET follow_revision=$5
            WHERE project_id=$1 AND login=$2 AND role=$3 AND workload=$4",
        )
        .bind(project)
        .bind(&login)
        .bind(&preset.role)
        .bind(&preset.workload)
        .bind(follow.then(Uuid::new_v4))
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "DELETE FROM model_presets WHERE project_id=$1 AND login=$2 AND role=$3 AND workload=$4",
        )
        .bind(project)
        .bind(&login)
        .bind(&preset.role)
        .bind(&preset.workload)
        .execute(&mut *tx)
        .await?;
        if !reset {
            preset.insert(&mut tx, project, &login, follow).await?;
        }
    }
    tx.commit().await?;
    app.private_changed(&login);
    Ok(Json(json!({"ok":true})))
}

#[derive(Deserialize)]
pub(super) struct Fill {
    preview: Preview,
    additions: Vec<Saved>,
}

pub(super) async fn fill(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(project): Path<Uuid>,
    Json(Fill { preview, additions }): Json<Fill>,
) -> Api {
    let mut tx = begin(&app, project, &login, Some(&preview)).await?;
    if additions.is_empty() || preview.presets.len() + additions.len() != 16 {
        return Err(bad("Include every missing preset."));
    }
    let mut slots = std::collections::HashSet::new();
    for Saved { preset: p, .. } in preview.presets.iter().chain(&additions) {
        p.validate()?;
        if !slots.insert((&p.role, &p.workload)) {
            return Err(bad("Include each role and workload only once."));
        }
    }
    if additions.iter().any(|entry| {
        let p = &entry.preset;
        entry.follow_latest
            || p.open()
            || p.provider == "opencode"
            || p.fallback.as_ref().is_some_and(|f| f.allow_unknown)
    }) {
        return Err(bad(
            "Suggested presets need an explicit choice and known fallback usage.",
        ));
    }
    let stored = current(&mut tx, project, &login).await?;
    if !preview.presets.iter().all(|p| stored.contains(p)) || stored.len() != preview.presets.len()
    {
        // A retry after a lost response can succeed only for the exact result.
        if stored.len() == 16
            && preview
                .presets
                .iter()
                .chain(&additions)
                .all(|p| stored.contains(p))
        {
            return Ok(Json(json!({"added":0})));
        }
        return Err(conflict(
            "Your presets changed. Review the updated preview before saving.",
        ));
    }
    for p in &additions {
        p.preset.insert(&mut tx, project, &login, false).await?;
    }
    tx.commit().await?;
    app.private_changed(&login);
    Ok(Json(json!({"added":additions.len()})))
}
