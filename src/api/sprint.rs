//! An explicit launch uses the existing checked Sprint admission. Text in
//! an Ask, a steering message or a shared document never reaches this path.
use super::defaults::Launch;
use super::{Api, App, LOCAL, Postgres, Transaction, Turn, Uuid, bad, conflict};
use crate::models::{self, Selection};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Command {
    Preview {
        number: i32,
        user: String,
        timeout_seconds: u64,
        from_run: Option<Uuid>,
    },
    // The local CLI requests the current saved settings atomically. There
    // is no client preview or second read to reconstruct on an exact retry.
    Cli {
        number: i32,
        use_current: bool,
    },
}

impl Command {
    pub(super) async fn prepare(
        self,
        app: &App,
        tx: &mut Transaction<'_, Postgres>,
        project: Uuid,
        login: &str,
        turn: &mut Turn,
    ) -> Api<()> {
        if turn.request_id.is_none_or(|key| key.is_nil())
            || turn.kind != "sprint"
            || turn.role.as_deref() != Some("DEV")
            || turn.conversation_id.is_some()
            || !turn.prompt.is_empty()
            || (turn.launch.is_none() && turn.max_units.unwrap_or(1) != 1)
            || turn.wake_on_jobs
            || turn.mixed_helpers.is_some()
            || turn.spec_review.is_some()
            || turn.stream_split.is_some()
        {
            return Err(bad("Use a new planned and reviewed Team sprint."));
        }
        let number = match self {
            Self::Preview {
                number,
                user,
                timeout_seconds,
                from_run,
            } => {
                if matches!(turn.launch, Some(Launch::Cli { .. }))
                    || turn.feature_id.is_none()
                    || turn.expected_plan_revision.is_none()
                    || turn.expected_environment_revision.is_none()
                    || [&turn.selection, &turn.planner, &turn.reviewer]
                        .iter()
                        .any(|s| !s.as_ref().is_some_and(Selection::seat_choice))
                {
                    return Err(bad(
                        "Check the feature, the dev target and the model of all three seats before sending.",
                    ));
                }
                let actor = if login == LOCAL {
                    app.access().owner
                } else {
                    login.into()
                };
                if user != actor || timeout_seconds != app.cfg.timeout {
                    return Err(conflict(
                        "Your account or step limit changed. Review the current settings.",
                    ));
                }
                if let Some(run) = from_run {
                    check_chat(tx, project, login, run).await?;
                }
                number
            }
            Self::Cli {
                number,
                use_current,
            } => {
                if !use_current
                    || matches!(turn.launch, Some(Launch::Preview(_)))
                    || turn.feature_id.is_some()
                    || turn.expected_plan_revision.is_some()
                    || turn.expected_environment_revision.is_some()
                    || turn.selection.is_some()
                    || turn.planner.is_some()
                    || turn.reviewer.is_some()
                {
                    return Err(bad("Use sf sprint with a project and a feature number."));
                }
                // A model named on the command line replaces these next
                // (`Launch::Cli`).
                for (role, seat) in [
                    ("DEV", &mut turn.selection),
                    ("PLN", &mut turn.planner),
                    ("REV", &mut turn.reviewer),
                ] {
                    *seat = Some(models::seat(tx, project, login, role, "big").await?);
                }
                number
            }
        };
        let (id, title, summary, criteria, status, blocked) =
            sqlx::query_as::<_, (Uuid, String, String, String, String, bool)>(
                "SELECT f.id,f.title,f.summary,f.criteria,f.status,
                EXISTS(SELECT FROM feature_blockers b JOIN features dep ON dep.id=b.blocker_id
                       WHERE b.feature_id=f.id AND dep.status<>'shipped')
             FROM feature_numbers n JOIN features f ON f.id=n.feature_id
             WHERE n.project_id=$1 AND n.number=$2 AND ($3::uuid IS NULL OR n.feature_id=$3)",
            )
            .bind(project)
            .bind(number)
            .bind(turn.feature_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| {
                conflict("Feature unavailable. Check its number in this project's Roadmap.")
            })?;
        if matches!(status.as_str(), "retired" | "shipped") {
            return Err(bad(
                "Choose an open feature or reopen this card on the Roadmap.",
            ));
        }
        if blocked {
            return Err(conflict(
                "Review the pending blockers on this feature before starting a sprint.",
            ));
        }
        if criteria.trim().is_empty() {
            return Err(bad(
                "Save acceptance criteria on this feature before starting a sprint.",
            ));
        }
        let scope = format!("{title}\n{summary}");
        turn.prompt = format!(
            "{}\n\nAcceptance criteria\n{}",
            scope.trim(),
            criteria.trim()
        );
        if turn.prompt.len() > 32768 {
            return Err(bad(
                "Shorten the feature scope and acceptance criteria to 32 KiB combined.",
            ));
        }
        turn.feature_id = Some(id);
        Ok(())
    }
}

async fn check_chat(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    login: &str,
    run: Uuid,
) -> Api<()> {
    // Wait for a competing submission. Read the current turn only once its
    // chat lock is ours, without copying private messages into the sprint.
    let chat = sqlx::query_scalar::<_, Uuid>(
        "SELECT c.id FROM conversations c JOIN runs r ON r.conversation_id=c.id
         WHERE r.id=$1 AND c.project_id=$2 AND c.owner_login=$3 FOR SHARE OF c",
    )
    .bind(run)
    .bind(project)
    .bind(login)
    .fetch_one(&mut **tx)
    .await?;
    if !sqlx::query_scalar::<_, bool>(
        "SELECT id=$2 AND status NOT IN ('running','queued') FROM runs
         WHERE conversation_id=$1 ORDER BY created_at DESC,id DESC LIMIT 1",
    )
    .bind(chat)
    .bind(run)
    .fetch_one(&mut **tx)
    .await?
    {
        return Err(conflict(
            "This chat changed or is busy. Check the latest turn before starting a sprint.",
        ));
    }
    Ok(())
}

// Keep the existing form's ability to run independent assignments. When
// either launch uses a shortcut, serialize both directions on the same card.
pub(super) async fn reserve(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    feature: Uuid,
    command: bool,
) -> Api<()> {
    sqlx::query(
        "SELECT 1 FROM feature_numbers WHERE project_id=$1 AND feature_id=$2 FOR NO KEY UPDATE",
    )
    .bind(project)
    .bind(feature)
    .fetch_one(&mut **tx)
    .await?;
    if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT FROM runs r LEFT JOIN run_requests q ON q.run_id=r.id
            WHERE r.feature_id=$1 AND r.kind='sprint' AND r.status IN ('queued','running')
              AND ($2 OR q.sprint_go))",
    )
    .bind(feature)
    .bind(command)
    .fetch_one(&mut **tx)
    .await?
    {
        return Err(conflict(
            "A sprint is already active for this feature. Check Sprints or wait for it to finish.",
        ));
    }
    Ok(())
}
