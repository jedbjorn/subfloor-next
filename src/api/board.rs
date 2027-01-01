//! Private placement of stopped assignments. This never updates the run, its
//! review or Check in. New activity takes precedence even after a filing.
use super::*;
use crate::changes::What;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Filing {
    history: bool,
    token: String,
}

pub(crate) async fn file(
    State(app): State<App>,
    Extension(Operator(login)): Actor,
    Path(id): Path<Uuid>,
    Json(wish): Json<Filing>,
) -> Api {
    let mut tx = app.db.begin().await?;
    // Serialize with continuation, cancellation, resume and another filing.
    // Read board_stop in a fresh statement after waiting for those locks.
    let project = sqlx::query_scalar::<_, Uuid>(
        "SELECT c.project_id FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
         WHERE r.id=$1 AND c.owner_login=$2 AND r.kind IN ('sprint','build')
           AND r.job_parent IS NULL AND r.sprint_run IS NULL
         FOR UPDATE OF r FOR SHARE OF c,m",
    )
    .bind(id)
    .bind(&login)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(unavailable_link)?;
    sqlx::query("SELECT id FROM runs WHERE id IN (SELECT follow_ups($1)) FOR UPDATE")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let current = sqlx::query_scalar::<_, Option<Value>>("SELECT board_stop($1,$2,$3)")
        .bind(id)
        .bind(project)
        .bind(&login)
        .fetch_one(&mut *tx)
        .await?;
    if !current.is_some_and(|s| s["token"] == wish.token && s["history"] == !wish.history) {
        return Err(conflict(
            "This work changed. Check its current status in Sprints.",
        ));
    }
    if wish.history {
        sqlx::query(
            "INSERT INTO work_history(run_id,login,token) VALUES($1,$2,$3)
             ON CONFLICT (run_id,login) DO UPDATE SET token=excluded.token",
        )
        .bind(id)
        .bind(&login)
        .bind(wish.token)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query("DELETE FROM work_history WHERE run_id=$1 AND login=$2")
            .bind(id)
            .bind(&login)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    app.private_changed_in(&login, What::of(id));
    ok()
}
