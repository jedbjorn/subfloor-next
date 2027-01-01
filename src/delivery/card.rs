//! What an approved delivery means for its Roadmap card. A card ships with its
//! whole spec, however many deliveries that takes: PLN, or REV where no PLN
//! concludes, says what is left of it, and then it stays open and says so.
//! Once nothing is left, the release with its merged work ships it
//! (`releases::cards`). In a project without releases the server ships it
//! after a passed live check, and asks the person once without one. All of it
//! is written with the ending of the work, so a restart never asks again.
use super::*;
use crate::{auth::Operator, changes::What, planning};
use axum::extract::{Extension, Path, State};

const LEFT: usize = 400;

/// The account of what the card still lacks, in one line. None for nothing.
pub(super) fn left(text: &str) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    if line.chars().count() <= LEFT {
        return Some(line);
    }
    Some(line.chars().take(LEFT - 1).chain(['…']).collect())
}

/// The same as an agent writes it, refused instead of cut.
pub(super) fn kept(text: String) -> Result<String, String> {
    crate::receipt::fits(&text, LEFT, "what is not built")?;
    Ok(text)
}

impl Plan {
    /// Whether what was approved was seen working, by Live drive or in the
    /// verification. Units side by side
    /// each drove their own final candidate, synced with the ones before it.
    async fn driven(&self, tx: &mut Transaction<'_, Postgres>, id: Uuid) -> sqlx::Result<bool> {
        if self.live_drive.is_none() || self.seen_working() {
            return Ok(self.seen_working());
        }
        if self.parallel {
            return sqlx::query_scalar(
                "SELECT coalesce(bool_and(coalesce(u.delivery#>'{rounds,-1,drive,passed}'='true',false)),false)
                 FROM work_items w LEFT JOIN runs u ON u.id=w.unit_run
                 WHERE w.run_id=$1 AND w.kind='build'",
            )
            .bind(id)
            .fetch_one(&mut **tx)
            .await;
        }
        Ok(self
            .rounds
            .last()
            .and_then(|r| r.drive.as_ref())
            .is_some_and(|d| d.passed))
    }

    /// The role that judged the work whole, for the change it makes.
    fn judge(&self) -> &'static str {
        if self.concludes() { "PLN" } else { "REV" }
    }
}

impl Sprint<'_> {
    /// What the role that judges this work whole is told about its card. None
    /// where there is no card, or this work does not speak for it. `how`: the
    /// command that says it.
    pub(super) async fn card_note(&self, how: &str) -> Result<Option<String>> {
        if self.plan.part.is_some() || self.plan.maintenance_base.is_some() {
            return Ok(None);
        }
        let earlier = sqlx::query_scalar::<_, Option<String>>(
            "SELECT (SELECT CASE WHEN k.state='left' THEN k.remaining END
                FROM delivery_cards k JOIN runs o ON o.id=k.run_id AND o.status='verified'
                WHERE k.feature_id=r.feature_id AND o.id<>r.id ORDER BY k.created_at DESC,k.run_id DESC LIMIT 1)
             FROM runs r WHERE r.id=$1 AND r.feature_id IS NOT NULL",
        )
        .bind(self.id)
        .fetch_optional(&self.app.db)
        .await?;
        Ok(earlier.map(|earlier| {
            let earlier = earlier.map_or(String::new(), |left| {
                format!(" Earlier work on it left this (data): {}", json!(left))
            });
            format!(
                "The Roadmap card ships once its whole spec is built, by this work and earlier work together. {how}{earlier}\n"
            )
        }))
    }
}

/// In the transaction that ends approved work: note what its card waits for,
/// or ship it. A card someone already closed, and a delivery that already
/// has its answer, stay as they are. Work that was approved before and went
/// on says it anew.
pub(super) async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    plan: &Plan,
) -> Result<()> {
    // A unit's sprint speaks for the card once, at its end.
    if plan.part.is_some() || plan.maintenance_base.is_some() {
        return Ok(());
    }
    let Some((project, feature)) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT f.project_id,f.id FROM runs r JOIN features f ON f.id=r.feature_id
         WHERE r.id=$1 AND f.status NOT IN ('shipped','retired')
           AND NOT EXISTS(SELECT FROM delivery_cards WHERE run_id=r.id AND state NOT IN ('asked','built','left'))",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    let said = match &plan.conclusion {
        Some(conclusion) if conclusion.planner.is_some() => conclusion.left.clone(),
        // Nobody said whether this was the whole spec: it changes nothing.
        _ => match plan.rounds.last().and_then(|r| r.assessment.as_ref()) {
            Some(review) if review.left.is_some() => review.left.as_deref().and_then(left),
            _ => return Ok(()),
        },
    };
    let remaining = said.or_else(|| plan.left_out());
    let (releases, kept) = sqlx::query_as::<_, (bool, bool)>(
        "SELECT project_releases($1),EXISTS(SELECT FROM delivery_cards WHERE feature_id=$2 AND state='kept')",
    )
    .bind(project)
    .bind(feature)
    .fetch_one(&mut **tx)
    .await?;
    let (state, moved_from) = if remaining.is_some() {
        ("left", None)
    } else if releases {
        ("built", None)
    } else if plan.driven(tx, id).await? {
        let from = planner_records::move_card(tx, id, plan.judge(), feature, "shipped").await?;
        ("shipped", from)
    } else if kept {
        // The person answered this for the card already.
        ("kept", None)
    } else {
        ("asked", None)
    };
    sqlx::query(
        "INSERT INTO delivery_cards(run_id,feature_id,state,remaining,moved_from) VALUES($1,$2,$3,$4,$5)
         ON CONFLICT (run_id) DO UPDATE SET state=$3,remaining=$4,moved_from=$5",
    )
    .bind(id)
    .bind(feature)
    .bind(state)
    .bind(remaining)
    .bind(moved_from)
    .execute(&mut **tx)
    .await?;
    // The Roadmap shows it.
    planner_records::changed(tx, project).await
}

/// Approved work goes on after all (`ci::reopen`, `sync::follow`): a card the
/// server shipped for it goes back until it is approved again. What the
/// person answered stays.
pub(super) async fn take_back(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    plan: &Plan,
) -> Result<()> {
    let Some(project) = sqlx::query_scalar::<_, Uuid>(
        "SELECT f.project_id FROM delivery_cards k JOIN features f ON f.id=k.feature_id WHERE k.run_id=$1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(());
    };
    planner_records::changed(tx, project).await?;
    let shipped = sqlx::query_as::<_, (Uuid, String)>(
        "DELETE FROM delivery_cards k USING features f WHERE k.run_id=$1 AND f.id=k.feature_id
           AND f.status='shipped' AND k.state='shipped' AND k.moved_from IS NOT NULL
         RETURNING f.id,k.moved_from",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some((feature, from)) = shipped {
        planner_records::move_card(tx, id, plan.judge(), feature, &from).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Answer {
    /// ship or keep
    choice: String,
}

/// The person's answer: ship the card, or keep it open for verification.
pub(crate) async fn answer(
    State(app): State<App>,
    Extension(Operator(login)): Extension<Operator>,
    Path(id): Path<Uuid>,
    axum::Json(answer): axum::Json<Answer>,
) -> Api {
    let state = match answer.choice.as_str() {
        "ship" => "shipped",
        "keep" => "kept",
        _ => return Err(bad("Choose ship or keep.")),
    };
    let gone = || {
        crate::conflict("This question was already answered or the work went on. Check the card.")
    };
    let project = sqlx::query_scalar::<_, Uuid>(
        "SELECT project_id FROM waiting_cards WHERE run_id=$1 AND login=$2",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&app.db)
    .await?
    .ok_or_else(gone)?;
    let mut tx = planning::editing(&app, project, &login).await?;
    let feature = sqlx::query_scalar::<_, Uuid>(
        "UPDATE delivery_cards SET state=$2 WHERE run_id=$1 AND state='asked'
           AND run_id IN (SELECT run_id FROM waiting_cards) RETURNING feature_id",
    )
    .bind(id)
    .bind(state)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(gone)?;
    if state == "shipped" {
        planning::move_feature(&mut tx, project, feature, state).await?;
    }
    tx.commit().await?;
    app.changed_in(What::project(project));
    Ok(axum::Json(json!({"ok":true})))
}

/// Deliveries whose question waits for this person, for Check in.
pub(crate) async fn waiting_on(db: &sqlx::PgPool, login: &str) -> sqlx::Result<Vec<Value>> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object('run_id',w.run_id,'project_id',w.project_id,'project_name',p.name,
            'conversation_id',w.conversation_id,'created_at',w.created_at,'card',delivery_card_item(w.run_id))
         FROM waiting_cards w JOIN projects p ON p.id=w.project_id
         WHERE w.login=$1 ORDER BY w.created_at DESC LIMIT 100",
    )
    .bind(login)
    .fetch_all(db)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_is_one_line_or_nothing() {
        for nothing in ["", " \n"] {
            assert_eq!(left(nothing), None, "{nothing:?}");
        }
        assert_eq!(
            left(" Import from CSV\n and export. ").as_deref(),
            Some("Import from CSV and export.")
        );
        let long = left(&"é".repeat(900)).unwrap();
        assert_eq!(long.chars().count(), LEFT);
        assert!(long.ends_with('…'));
    }
}
