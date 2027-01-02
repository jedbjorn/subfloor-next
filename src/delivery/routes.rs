//! The planner manages the work that runs: sprints, mini-sprints and single
//! Builds. On the operator's instruction in the planner's chat, PLN may set
//! the model for a seat of that operator's active work, or act on it
//! (`manage`). One count numbers all of it, so `sprint` is the number of any
//! of them. PLN does it with `sc sprint`, in this turn only; the host checks
//! the sprint and the model before anything changes. The operator's own picks
//! still come first.
use super::{
    Plan,
    limits::{go_on, listed, waiting_seat},
    manage::{self, Act},
};
use crate::{
    App,
    changes::{About, What},
    marks::{self, Acting, Args},
    models::{self, Lead},
    runner::limits::{clock, provider_name},
};
use serde_json::{Value, json};
use uuid::Uuid;

struct Route {
    sprint: i32,
    role: String,
    unit: Option<usize>,
    provider: String,
    model: String,
    effort: Option<String>,
}

/// What a planner turn may change, offered only in a turn the operator
/// started in the planner's own chat.
pub(crate) struct Offer {
    app: App,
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
    let sprints = sqlx::query_as::<_, (i32, String, Value, Value, Value, Value, bool, String, Option<Value>)>(
        "SELECT w.number,w.title,coalesce(r.delivery,'null'),coalesce((SELECT jsonb_agg(jsonb_build_array(o.role,o.unit,o.provider,o.model,o.set_by)
                ORDER BY o.created_at) FROM route_overrides o WHERE o.run_id=r.id),'[]'),
            -- Units with runs of their own wait at a limit by themselves.
            coalesce((SELECT jsonb_agg(jsonb_build_object('unit',i.unit,'seat',u.delivery#>'{paused,seat}',
                    'provider',u.delivery#>'{paused,provider}','reset_at',u.delivery#>'{paused,reset_at}') ORDER BY i.unit)
                FROM work_items i JOIN runs u ON u.id=i.unit_run
                WHERE i.run_id=r.id AND u.status='blocked' AND u.delivery->>'stage'='limited'),'[]'),
            coalesce((SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object('unit',i.unit,'title',i.title,'state',i.state,
                    'waits',i.waits,'paused',nullif(i.on_hold,false),'question',left(coalesce(q.fields#>>'{0,question}',(SELECT string_agg('Q'||a.number||': '||a.body,' ' ORDER BY a.created_at) FROM questions a
                        WHERE a.run_id=u.id AND a.status='open'),u.question),1000)))
                    ORDER BY i.position)
                FROM work_items i LEFT JOIN runs u ON u.id=i.unit_run
                LEFT JOIN LATERAL (SELECT fields FROM run_questions WHERE run_id=u.id AND status='pending'
                    ORDER BY created_at DESC LIMIT 1) q ON true
                WHERE i.run_id=r.id),'[]'),r.on_hold,w.label,
            (SELECT jsonb_agg('Q'||q.number||': '||left(q.body,300) ORDER BY q.created_at,q.position) FROM questions q
                WHERE q.conversation_id=r.conversation_id AND q.status='open')
         FROM runs r JOIN conversations c ON c.id=r.conversation_id
         JOIN work_labels w ON w.run_id=r.id
         WHERE c.project_id=$1 AND c.owner_login=$2 AND r.sprint_run IS NULL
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
        .map(|(number, title, plan, picks, waiting, units, on_hold, label, asked)| {
            let pause = |p: &Value| {
                json!({"seat":p["seat"],"unit":p["unit"],"provider":p["provider"],
                    "until":p["reset_at"].as_i64().map(clock)})
            };
            let paused: Vec<_> = (plan["stage"] == "limited")
                .then(|| pause(&plan["paused"]))
                .into_iter()
                .chain(waiting.as_array().into_iter().flatten().map(pause))
                .collect();
            json!({"sprint":number,"kind":label,"title":title,"stage":plan["stage"],"paused":on_hold,"paused_at_limit":(!paused.is_empty()).then_some(paused),
                "preset":{"PLN":lead(&plan["planner"]),"DEV":lead(&plan["rounds"][0]["developer"]),
                    "REV":lead(&plan["reviewer"])},
                "picks":picks,"units":units,"open_questions":asked})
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
    // OpenCode: this person's own providers for this project.
    if let Ok((_, models)) = crate::runner::opencode::models(&app.cfg, login, Some(project)).await
        && !models.is_empty()
    {
        let levels = crate::runner::opencode::levels(&app.cfg, login).await;
        lists.insert(
            "opencode".into(),
            json!(
                models
                    .iter()
                    .map(
                        |m| json!({"model":m,"efforts":levels.get(m).cloned().unwrap_or_default()})
                    )
                    .collect::<Vec<_>>()
            ),
        );
    }
    let paused = if sprints
        .iter()
        .any(|s| s.2["stage"] == "limited" || s.4 != json!([]))
    {
        " Work with paused_at_limit waits on a usage limit and goes on by itself after it. Say so and offer to move that seat to another listed model: then it goes on at once."
    } else {
        ""
    };
    let guidance = format!(
        "\nActive work. You manage these sprints, mini-sprints and quick fixes with sc sprint, only when the person's current message asks for it: a model for a seat, pause, resume, order, skip, cancel, or tell DEV something. It takes the number of the work. Changing the spec stays theirs, and so does merging, except what starting it already allowed.{paused}\nActive now: {}\nListed models: {}\n",
        json!(active),
        Value::Object(lists)
    );
    Ok(Some(Offer {
        app: app.clone(),
        turn,
        login: login.into(),
        project,
        guidance,
    }))
}

const HELP: &str = "\
sc sprint route NUMBER PLN|DEV|REV PROVIDER MODEL [EFFORT] [--unit N]
  Run a seat, or one DEV unit, on a listed model from its next step for the rest of the work.
sc sprint pause NUMBER [--unit N]
  Hold it, or one unit. A step that runs finishes first. Allowed merges wait until you resume.
sc sprint resume NUMBER [--unit N]
  Go on, also after a pause for review rounds.
sc sprint order NUMBER UNIT [UNIT ...]
  What starts first.
sc sprint skip NUMBER UNIT
  Go on without a stuck unit and what needs it.
sc sprint cancel NUMBER
  Stop all of it for good. To make it wait, pause it.
sc sprint tell NUMBER \"TEXT\" [--unit N] [--question Q57]
  Steer DEV, in the person's sense. --question only when the text answers that open question.";

impl marks::Act for Offer {
    fn word(&self) -> &'static str {
        "sprint"
    }

    fn help(&self) -> String {
        HELP.into()
    }

    fn place(&self) -> marks::Place {
        marks::Place::Above
    }

    fn act(&self, mut args: Args) -> Acting<'_> {
        Box::pin(async move {
            let unclear = |why| marks::unclear(why, "sprint");
            let word = args.text("what to do").map_err(unclear)?;
            let done = if word == "route" {
                let route = Route::read(&mut args).map_err(unclear)?;
                self.set(route).await
            } else {
                let act = Act::read(&word, &mut args).map_err(unclear)?;
                self.act(&act).await
            };
            done.map_err(|why| format!("Nothing changed. {why}"))
        })
    }
}

impl Route {
    fn read(args: &mut Args) -> Result<Self, String> {
        let unit = args.count("unit")?.map(|u| u as usize);
        let route = Self {
            sprint: args.id("the number of the work")?,
            role: args.text("PLN, DEV or REV")?.to_ascii_uppercase(),
            unit,
            provider: args.text("the provider")?,
            model: args.text("a listed model")?,
            effort: args.next(),
        };
        args.end()?;
        Ok(route)
    }
}

impl Offer {
    /// One act on a piece of work, with the operator's own rights and no others.
    async fn act(&self, act: &Act) -> Result<String, String> {
        let app = &self.app;
        let number = act.sprint();
        let (id, conducted, label) = sqlx::query_as::<_, (Uuid, bool, String)>(
            "SELECT r.id,r.conducted,w.label FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN work_labels w ON w.run_id=r.id
             WHERE c.project_id=$1 AND c.owner_login=$2 AND w.number=$3 AND r.sprint_run IS NULL
               AND NOT r.cancel_requested AND r.status IN ('queued','running','blocked')",
        )
        .bind(self.project)
        .bind(&self.login)
        .bind(number)
        .fetch_optional(&app.db)
        .await
        .map_err(|_| UNAVAILABLE.to_owned())?
        .ok_or_else(|| format!("#{number} is not active work of yours in this project."))?;
        if !conducted && !matches!(act, Act::Tell { .. } | Act::Cancel { .. }) {
            return Err(format!(
                "{label} #{number} is one turn without review. It can only be told something or cancelled."
            ));
        }
        let what = |unit: &Option<i32>| match unit {
            Some(unit) => format!("Unit {unit} of {label} #{number}"),
            None => format!("{label} #{number}"),
        };
        let why = |e: crate::ApiError| e.1;
        Ok(match act {
            Act::Pause { unit, .. } => {
                manage::hold(app, &self.login, id, *unit, true)
                    .await
                    .map_err(why)?;
                format!(
                    "{} is paused. A step that runs now finishes first. Merges you allowed wait until you resume.",
                    what(unit)
                )
            }
            Act::Resume { unit, .. } => {
                manage::resume(app, &self.login, id, *unit)
                    .await
                    .map_err(why)?;
                format!("{} goes on.", what(unit))
            }
            Act::Order { units, .. } => {
                let now = manage::order(app, &self.login, id, units)
                    .await
                    .map_err(why)?;
                let now: Vec<_> = now.iter().map(i32::to_string).collect();
                format!("Next in {label} #{number}: unit {}.", now.join(", then "))
            }
            Act::Skip { unit, .. } => {
                let out = manage::skip(app, &self.login, id, *unit)
                    .await
                    .map_err(why)?;
                let out: Vec<_> = out.iter().map(i32::to_string).collect();
                format!(
                    "{label} #{number} goes on without unit {}.",
                    out.join(" and ")
                )
            }
            Act::Cancel { .. } => {
                crate::api::cancel_run(app, &self.login, id)
                    .await
                    .map_err(why)?;
                format!("{label} #{number} is cancelled. What it built so far stays in its chat.")
            }
            Act::Tell {
                unit,
                text,
                question,
                ..
            } => {
                let done = manage::tell(app, &self.login, id, *unit, text, question.as_deref())
                    .await
                    .map_err(why)?;
                format!(
                    "{}: {done}\n\n> {}",
                    what(unit),
                    text.trim().replace('\n', "\n> ")
                )
            }
        })
    }

    async fn set(&self, route: Route) -> Result<String, String> {
        let app = &self.app;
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
        let sprint = sqlx::query_as::<_, (Uuid, Value, String)>(
            "SELECT r.id,r.delivery,w.label FROM runs r JOIN conversations c ON c.id=r.conversation_id
             JOIN work_labels w ON w.run_id=r.id
             JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
             WHERE c.project_id=$1 AND c.owner_login=$2 AND w.number=$3 AND r.sprint_run IS NULL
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
                "#{} is not active work of yours in this project with a seat to set.",
                route.sprint
            )
        })?;
        let (id, plan, label) = sprint;
        if route.role == "PLN" && plan["planner"].is_null() {
            return Err(format!("{label} #{} has no planner seat.", route.sprint));
        }
        if let Some(unit) = route.unit
            && !plan["units"]
                .as_array()
                .is_some_and(|units| units.iter().any(|u| u["id"] == unit))
        {
            return Err(format!("{label} #{} has no unit {unit}.", route.sprint));
        }
        // The live list, as the operator's own pickers use it.
        listed(app, &self.login, id, &lead).await.map_err(|e| e.1)?;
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
        app.changed_in(What::of(id).on(About::Queue));
        let seat = match route.unit {
            Some(unit) => format!("DEV unit {unit}"),
            None => route.role,
        };
        Ok(format!(
            "{seat} of {label} #{} runs on {} · {}{} {} Your own picks still come first.",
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
