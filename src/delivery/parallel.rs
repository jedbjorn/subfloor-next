//! Units of a sprint side by side. The sprint's own run plans, writes the
//! reports and concludes; each unit that builds is a run of its own, reviewed
//! like any mini-sprint, in its own chat and worktree. This file is what the
//! record says about that: which sprints work this way and the plan a unit
//! starts with. `crate::conductor::parallel` launches and follows them, and
//! `branch` says how they become one candidate.
use super::*;
use units::State;

/// The unit of a sprint this run builds.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Part {
    pub(crate) sprint: Uuid,
    pub(crate) unit: usize,
    of: usize,
    /// What the unit is, where the request itself does not say it: a person
    /// went on with it in its chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task: Option<String>,
    /// What earlier units did and found, when this one started.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    results: Vec<Value>,
    /// It lands on the sprint's own branch and never opens a pull request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    local: bool,
}

const NOTE: &str = "One unit of a sprint. Do and judge this unit only, in whichever files it needs: the spec covers the whole sprint, and other units build the rest. Approved units land on the sprint branch, which must keep working with this one on it. The whole is checked, reviewed and merged once, at the end.";
impl Part {
    pub(super) fn describe(&self) -> Value {
        let mut unit =
            json!({"unit":self.unit,"of":self.of,"note":NOTE,"prior_unit_results":self.results});
        if let Some(task) = &self.task {
            unit["task"] = json!(task);
        }
        unit
    }

    /// The same for REV: DEV's account of what it built is no evidence, an
    /// investigation is (as in `Plan::review_units`).
    pub(super) fn judged(&self) -> Value {
        let mut unit = self.describe();
        for result in unit["prior_unit_results"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if let Some(built) = result.as_object_mut().filter(|r| r["kind"] == "build") {
                built.remove("summary");
            }
        }
        unit
    }
}

impl Plan {
    /// Whether this sprint's units run side by side.
    pub(crate) fn side_by_side(&self) -> bool {
        self.parallel
    }

    pub(crate) fn part(&self) -> Option<&Part> {
        self.part.as_ref()
    }

    /// A unit that lands on its sprint's branch: the sprint speaks for it.
    pub(super) fn lands(&self) -> bool {
        self.part.as_ref().is_some_and(|p| p.local)
    }

    /// The step the sprint's own run takes next while its units build: a
    /// report that is ready. None while it waits for them.
    pub(super) fn sprint_step(&self) -> Option<Next> {
        let mut reports: Vec<_> = self
            .units
            .iter()
            .filter(|u| self.report_unit(u.id) && u.state != State::Done && !u.on_hold)
            .filter(|u| u.requires().iter().all(|id| self.done(*id)))
            .collect();
        reports.sort_by_key(|u| u.order);
        reports.first().map(|u| Next::Unit(u.id))
    }

    fn done(&self, id: usize) -> bool {
        self.units
            .iter()
            .any(|u| u.id == id && u.state == State::Done)
    }

    /// The plan of the run that builds unit `id`: this sprint's reviewer,
    /// spec, decisions and settings, with rounds of its own.
    pub(crate) fn for_unit(&self, sprint: Uuid, id: usize) -> Result<Plan> {
        let mut done: Vec<_> = self
            .units
            .iter()
            .filter(|u| u.state == State::Done)
            .collect();
        done.sort_by_key(|u| u.order);
        let results = done.into_iter().map(|u| u.result()).collect();
        let mut plan: Plan = serde_json::from_value(serde_json::to_value(self)?)?;
        plan.stage = "development".into();
        plan.parallel = false;
        plan.part = Some(Part {
            sprint,
            unit: id,
            of: self.units.len(),
            task: None,
            results,
            local: true,
        });
        plan.without_planner();
        plan.max_units = 1;
        plan.units = Vec::new();
        plan.active_unit = None;
        plan.rounds = Vec::new();
        plan.escalations = Vec::new();
        plan.continued_after = 0;
        plan.paused = None;
        plan.ending = None;
        plan.liberties = None;
        plan.repairer = None;
        plan.repair_route_reason = None;
        Ok(plan)
    }

    /// A unit's sprint has the planner and speaks for the card.
    fn without_planner(&mut self) {
        self.feature_label = None;
        self.planner = None;
        self.planner_workload = None;
        self.planner_fallback = None;
        self.agreed = false;
    }

    /// A person goes on with a unit in its chat: the new work is still that
    /// unit, to the same spec.
    pub(crate) fn go_on_with(&mut self, before: Plan, task: String) {
        self.part = before.part.map(|part| Part {
            task: Some(task),
            ..part
        });
        self.plan = before.plan;
        self.without_planner();
    }
}

impl Sprint<'_> {
    /// Whether units can run side by side here. In a Solo project they go one
    /// after another.
    pub(super) async fn can_split(&self) -> Result<bool> {
        Ok(self.plan.max_units > 1
            && sqlx::query_scalar::<_, bool>(
                "SELECT p.mode<>'solo' FROM runs r JOIN conversations c ON c.id=r.conversation_id
                 JOIN projects p ON p.id=c.project_id WHERE r.id=$1",
            )
            .bind(self.id)
            .fetch_one(&self.app.db)
            .await?)
    }
}

/// A model picked for a seat on the sprint reaches its units: one that waits
/// at a limit goes on with it, and one running that seat can switch now. The
/// caller holds the sprint's row. Returns the units to interrupt, and whether
/// one that waited goes on.
pub(super) async fn forward(
    tx: &mut Transaction<'_, Postgres>,
    sprint: Uuid,
    role: &str,
    unit: Option<usize>,
    lead: &Lead,
    now: bool,
) -> sqlx::Result<(Vec<Uuid>, bool)> {
    let rows = sqlx::query_as::<_, (Uuid, Json<Plan>, String)>(
        "SELECT r.id,r.delivery,r.status FROM runs r
         WHERE r.id IN (SELECT unit_run FROM work_items WHERE run_id=$1 AND ($2::int IS NULL OR unit=$2))
           AND NOT r.cancel_requested AND r.status IN ('running','blocked') ORDER BY r.id FOR UPDATE",
    )
    .bind(sprint)
    .bind(unit.map(|u| u as i32))
    .fetch_all(&mut **tx)
    .await?;
    let (mut stopping, mut goes_on) = (Vec::new(), false);
    for (id, Json(mut plan), status) in rows {
        if status == "running" && now && limits::stage_seat(&plan.stage) == Some(role) {
            sqlx::query("UPDATE runs SET switch_requested=$2 WHERE id=$1")
                .bind(id)
                .bind(role)
                .execute(&mut **tx)
                .await?;
            stopping.push(id);
        } else if status == "blocked" && limits::waiting_seat(&plan, role, None) {
            limits::go_on(tx, id, &mut plan, lead).await?;
            goes_on = true;
        }
    }
    Ok((stopping, goes_on))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprint(units: Value, extra: Value) -> Plan {
        let lead = json!({"provider":"codex","model":null,"effort":null});
        let mut plan = json!({
            "stage":"development","reviewer":lead,"decisions":"d","workload":"big","fallback":null,"rounds":[],
            "active_unit":null,"live_drive":null,"planner":lead,"planner_workload":"big","legacy":false,
            "planner_fallback":null,"conclusion":null,"repairer":null,"repair_route_reason":null,"repairs":1,
            "plan":{"planner":lead,"route_reason":null,"tree":"t","feasible":true,"spec":"# S","reason":"r"},
            "parallel":true,"max_units":5,"units":units
        });
        plan.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(plan).unwrap()
    }

    fn unit(id: usize, kind: &str, state: &str, requires: &[usize]) -> Value {
        json!({"id":id,"order":id,"title":format!("U{id}"),"task":"do","kind":kind,"requires":requires,
            "state":state,"developer":null,"route_reason":null,"before":null,"after":null,
            "summary":(state=="done").then_some("found it"),"resumed":false,"started_ms":null,"ended_ms":null})
    }

    #[test]
    fn the_sprint_reports_and_waits_for_its_units() {
        let waiting = sprint(
            json!([
                unit(1, "build", "active", &[]),
                unit(2, "report", "pending", &[1])
            ]),
            json!({}),
        );
        assert_eq!(waiting.next(), None);
        let ready = sprint(
            json!([
                unit(1, "build", "active", &[]),
                unit(2, "report", "pending", &[])
            ]),
            json!({}),
        );
        assert_eq!(ready.next(), Some(Next::Unit(2)));
        let units = json!([
            unit(1, "build", "done", &[]),
            unit(2, "build", "done", &[1])
        ]);
        assert_eq!(sprint(units, json!({})).next(), None);
        // Without that they go one after another.
        let turns = sprint(
            json!([
                unit(1, "build", "done", &[]),
                unit(2, "build", "pending", &[])
            ]),
            json!({"parallel":false}),
        );
        assert_eq!(turns.next(), Some(Next::Unit(2)));
    }

    #[test]
    fn a_unit_starts_with_the_sprints_terms_and_rounds_of_its_own() {
        let whole = sprint(
            json!([
                unit(1, "report", "done", &[]),
                unit(2, "build", "pending", &[1])
            ]),
            json!({"yolo":true,"live_drive":"script"}),
        );
        let part = whole.for_unit(Uuid::nil(), 2).unwrap();
        assert_eq!(part.next(), Some(Next::Develop));
        assert!(part.planner.is_none() && part.yolo && part.live_drive.is_some());
        assert_eq!(part.spec(), Some("# S"));
        assert!(!part.multi() && !part.side_by_side());
        let said = part.part().unwrap().describe();
        assert_eq!((&said["unit"], &said["of"]), (&json!(2), &json!(2)));
        assert_eq!(said["prior_unit_results"][0]["summary"], "found it");
        assert_eq!(part.part().unwrap().judged(), said);
        let later = sprint(
            json!([
                unit(1, "build", "done", &[]),
                unit(2, "build", "pending", &[1])
            ]),
            json!({}),
        );
        let later = later.for_unit(Uuid::nil(), 2).unwrap();
        let judged = later.part().unwrap().judged();
        assert_eq!(judged["prior_unit_results"][0]["title"], json!("U1"));
        assert!(judged["prior_unit_results"][0].get("summary").is_none());
    }
}
