//! The sprint's planner manages it. On the operator's instruction in the
//! planner's chat, PLN may set the model for a seat of one of that
//! operator's active sprints. Only a whole reply for the current turn
//! counts, as for DevOps operations; the host checks the sprint and the
//! model before anything changes. The operator's own picks still come first.
use super::{
    Plan,
    limits::{go_on, listed, waiting_seat},
};
use crate::{
    App,
    models::{self, Lead},
    runner::limits::{clock, provider_name},
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    version: u8,
    turn: String,
    route: Route,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    sprint: i32,
    role: String,
    #[serde(default)]
    unit: Option<usize>,
    provider: String,
    model: String,
    #[serde(default)]
    effort: Option<String>,
}

/// What a planner turn may change, offered only in a turn the operator
/// started in the planner's own chat.
pub(crate) struct Offer {
    turn: Uuid,
    login: String,
    project: Uuid,
    pub(crate) guidance: String,
}

/// The operator's active sprints in this project and the live model lists,
/// or nothing when there is no sprint to manage.
pub(crate) async fn offer(
    app: &App,
    login: &str,
    project: Uuid,
    turn: Uuid,
) -> anyhow::Result<Option<Offer>> {
    let sprints = sqlx::query_as::<_, (i32, String, Value, Value, Value)>(
        "SELECT w.number,w.title,r.delivery,coalesce((SELECT jsonb_agg(jsonb_build_array(o.role,o.unit,o.provider,o.model,o.set_by)
                ORDER BY o.created_at) FROM route_overrides o WHERE o.run_id=r.id),'[]'),
            -- Units with runs of their own wait at a limit by themselves.
            coalesce((SELECT jsonb_agg(jsonb_build_object('unit',i.unit,'seat',u.delivery#>'{paused,seat}',
                    'provider',u.delivery#>'{paused,provider}','reset_at',u.delivery#>'{paused,reset_at}') ORDER BY i.unit)
                FROM work_items i JOIN runs u ON u.id=i.unit_run
                WHERE i.run_id=r.id AND u.status='blocked' AND u.delivery->>'stage'='limited'),'[]')
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN work_labels w ON w.run_id=r.id
         WHERE c.project_id=$1 AND c.owner_login=$2 AND r.kind='sprint' AND r.delivery IS NOT NULL
           AND NOT r.cancel_requested AND w.number IS NOT NULL
           AND (r.status IN ('queued','running')
                OR (r.status='blocked' AND r.delivery->>'stage' IN ('limited','escalated')))
         ORDER BY w.number",
    )
    .bind(project)
    .bind(login)
    .fetch_all(&app.db)
    .await?;
    if sprints.is_empty() {
        return Ok(None);
    }
    let lead = |v: &Value| {
        [
            v["provider"].as_str(),
            v["model"].as_str(),
            v["effort"].as_str(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    };
    let active: Vec<Value> = sprints
        .iter()
        .map(|(number, title, plan, picks, waiting)| {
            let units: Vec<_> = plan["units"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|u| u["id"].clone())
                .collect();
            let pause = |p: &Value| {
                json!({"seat":p["seat"],"unit":p["unit"],"provider":p["provider"],
                    "until":p["reset_at"].as_i64().map(clock)})
            };
            let paused: Vec<_> = (plan["stage"] == "limited")
                .then(|| pause(&plan["paused"]))
                .into_iter()
                .chain(waiting.as_array().into_iter().flatten().map(pause))
                .collect();
            json!({"sprint":number,"title":title,"stage":plan["stage"],"paused_at_limit":(!paused.is_empty()).then_some(paused),
                "preset":{"PLN":lead(&plan["planner"]),"DEV":lead(&plan["rounds"][0]["developer"]),
                    "REV":lead(&plan["reviewer"])},
                "picks":picks,"units":units})
        })
        .collect();
    let mut lists = serde_json::Map::new();
    for provider in ["claude", "codex"] {
        let listing = models::available(app, login, provider).await;
        if listing.usable() {
            lists.insert(
                provider.into(),
                json!(
                    listing
                        .models()
                        .iter()
                        .map(|m| json!({"model":m.id(),"efforts":m.efforts()}))
                        .collect::<Vec<_>>()
                ),
            );
        }
    }
    // OpenCode: this person's own providers for this project, DEV seats only.
    if let Ok((_, models)) = crate::runner::opencode::models(&app.cfg, login, Some(project)).await
        && !models.is_empty()
    {
        lists.insert(
            "opencode".into(),
            json!(
                models
                    .iter()
                    .map(|m| json!({"model":m,"efforts":[],"seats":["DEV"]}))
                    .collect::<Vec<_>>()
            ),
        );
    }
    let paused = if sprints
        .iter()
        .any(|s| s.2["stage"] == "limited" || s.4 != json!([]))
    {
        " A sprint with paused_at_limit waits on a usage limit and goes on by itself after it. Say so and offer to move that seat to another listed model: then it goes on at once."
    } else {
        ""
    };
    let example = json!({"version":1,"turn":turn,"route":{"sprint":active[0]["sprint"],"role":"DEV",
        "unit":null,"provider":"codex","model":"<a listed model>","effort":null}});
    let guidance = format!(
        "\nSprint seats. You manage these active sprints. Only when the operator's current message asks you to change which model runs a seat (PLN, DEV or REV, or one DEV unit), reply with exactly this one JSON object and nothing else:\n{example}\nIt applies from that seat's next step for the rest of the sprint. The operator's own picks come first. Use only a model and effort from the lists; an OpenCode model takes only a DEV seat, with effort null. Otherwise answer normally and never emit this object.{paused}\nActive sprints: {}\nListed models: {}\n",
        json!(active),
        Value::Object(lists)
    );
    Ok(Some(Offer {
        turn,
        login: login.into(),
        project,
        guidance,
    }))
}

impl Offer {
    /// The receipt that replaces a route reply, or None for an ordinary one.
    pub(crate) async fn apply(&self, app: &App, answer: &str) -> Option<String> {
        let text = answer.trim();
        let text = text
            .strip_prefix("```json")
            .or_else(|| text.strip_prefix("```"))
            .and_then(|t| t.strip_suffix("```"))
            .map_or(text, str::trim);
        if !text.starts_with('{') || !text.contains("\"route\"") {
            return None;
        }
        Some(match self.set(app, text).await {
            Ok(line) => line,
            Err(why) => format!("No model changed. {why}"),
        })
    }

    async fn set(&self, app: &App, text: &str) -> Result<String, String> {
        let reply: Reply = serde_json::from_str(text)
            .map_err(|_| "Ask again with one sprint, seat and listed model.".to_owned())?;
        if reply.version != 1 || reply.turn != self.turn.to_string() {
            return Err("That instruction was not for this turn.".into());
        }
        let route = reply.route;
        if !matches!(route.role.as_str(), "PLN" | "DEV" | "REV")
            || route
                .unit
                .is_some_and(|u| route.role != "DEV" || !(1..=10).contains(&u))
        {
            return Err("Pick PLN, DEV or REV, and a unit only for DEV.".into());
        }
        let lead = Lead {
            provider: route.provider,
            model: Some(route.model),
            effort: route.effort.filter(|e| !e.is_empty() && e != "default"),
        };
        let mut tx = app.db.begin().await.map_err(|_| UNAVAILABLE.to_owned())?;
        // The sprint must be this operator's, in this planner's project,
        // still active, and have that seat.
        let sprint = sqlx::query_as::<_, (Uuid, Value)>(
            "SELECT r.id,r.delivery FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN work_labels w ON w.run_id=r.id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             WHERE c.project_id=$1 AND c.owner_login=$2 AND w.number=$3 AND r.kind='sprint'
               AND r.delivery IS NOT NULL AND NOT r.cancel_requested
               AND (r.status IN ('queued','running')
                    OR (r.status='blocked' AND r.delivery->>'stage' IN ('limited','escalated')))
             FOR UPDATE OF r FOR SHARE OF c,m",
        )
        .bind(self.project)
        .bind(&self.login)
        .bind(route.sprint)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| UNAVAILABLE.to_owned())?
        .ok_or_else(|| {
            format!(
                "Sprint #{} is not an active sprint of yours in this project.",
                route.sprint
            )
        })?;
        let (id, plan) = sprint;
        if route.role == "PLN" && plan["planner"].is_null() {
            return Err(format!("Sprint #{} has no planner seat.", route.sprint));
        }
        if let Some(unit) = route.unit
            && !plan["units"]
                .as_array()
                .is_some_and(|units| units.iter().any(|u| u["id"] == unit))
        {
            return Err(format!("Sprint #{} has no unit {unit}.", route.sprint));
        }
        // The live list, as the operator's own pickers use it.
        listed(app, &self.login, id, &route.role, &lead)
            .await
            .map_err(|e| e.1)?;
        sqlx::query(
            "INSERT INTO route_overrides(run_id,role,unit,provider,model,effort,set_by,set_by_run)
             VALUES($1,$2,$3,$4,$5,$6,'planner',$7)",
        )
        .bind(id)
        .bind(&route.role)
        .bind(route.unit.map(|u| u as i32))
        .bind(&lead.provider)
        .bind(&lead.model)
        .bind(&lead.effort)
        .bind(self.turn)
        .execute(&mut *tx)
        .await
        .map_err(|_| UNAVAILABLE.to_owned())?;
        // The seat a usage limit paused goes on with it now.
        let side_by_side = plan["parallel"] == true;
        let mut goes_on = false;
        if let Ok(mut plan) = serde_json::from_value::<Plan>(plan)
            && waiting_seat(&plan, &route.role, route.unit)
        {
            go_on(&mut tx, id, &mut plan, &lead)
                .await
                .map_err(|_| UNAVAILABLE.to_owned())?;
            goes_on = true;
        }
        if side_by_side && route.role != "PLN" {
            goes_on |= super::parallel::forward(&mut tx, id, &route.role, route.unit, &lead, false)
                .await
                .map_err(|_| UNAVAILABLE.to_owned())?
                .1;
        }
        tx.commit().await.map_err(|_| UNAVAILABLE.to_owned())?;
        app.changed();
        let seat = match route.unit {
            Some(unit) => format!("DEV unit {unit}"),
            None => route.role,
        };
        Ok(format!(
            "{seat} of Sprint #{} runs on {} · {}{} {} Your own picks still come first.",
            route.sprint,
            provider_name(&lead.provider),
            lead.model.as_deref().unwrap_or_default(),
            lead.effort.map(|e| format!(" · {e}")).unwrap_or_default(),
            if goes_on {
                "and goes on now."
            } else {
                "from its next step."
            }
        ))
    }
}

const UNAVAILABLE: &str = "The server could not save it. Try again.";
