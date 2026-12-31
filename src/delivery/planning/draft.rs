//! What PLN marks when it plans: `sc plan`.
use super::*;
use crate::marks::{Args, Landing, Mark};
use sqlx::PgConnection;
use units::Task;

#[derive(Serialize, Deserialize, Default)]
pub(super) struct Draft {
    pub(super) feasible: Option<bool>,
    /// Private notes on a ready plan, or what blocks it.
    pub(super) reason: String,
    pub(super) spec: String,
    pub(super) criteria: String,
    /// Each keeps its number: a dropped one leaves its place empty.
    pub(super) units: Vec<Option<Task>>,
    pub(super) estimate: Option<[u32; 2]>,
    /// The most units this work may have.
    limit: u8,
    /// This command gave the criteria.
    #[serde(skip)]
    gave: bool,
}

impl Draft {
    pub(super) fn new(limit: u8) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    /// A part that changes takes the word on the whole back.
    fn changed(&mut self, said: String) -> Result<String, String> {
        let again = match self.feasible.take() {
            Some(_) => " Mark sc plan ready again when the plan is whole.",
            None => "",
        };
        Ok(format!("{said}{again}"))
    }
}

impl Mark for Draft {
    const WORD: &'static str = "plan";
    const HELP: &'static str = r#"sc plan spec --file PATH      the whole spec in Markdown (or - for standard input)
sc plan criteria --file PATH  acceptance criteria, where nobody has written any
sc plan unit "NAME" "OUTCOME" one DEV turn of its own; the same name again replaces it
  --verify "TESTS"            the tests that cover it
  --after 1,2                 the units it builds on, by number
  --report                    a read-only investigation
sc plan drop NUMBER           take a unit out; the others keep their numbers
sc plan estimate LOW HIGH     minutes of AI agent execution after this plan
sc plan ready ["NOTES"]       DEV can start; notes stay private
sc plan blocked "WHY"         it cannot be built now: the blocker and a useful next step"#;

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        match args.text("what to mark")?.as_str() {
            "spec" => {
                self.spec = args.document("spec")?;
                self.changed("Spec saved.".into())
            }
            "criteria" => {
                self.criteria = args.document("list of criteria")?;
                self.gave = true;
                self.changed("Criteria saved.".into())
            }
            "unit" => {
                if self.limit < 2 {
                    return Err("This work is one DEV turn: put everything in the spec.".into());
                }
                let verify = args.option("verify")?.unwrap_or_default();
                let report = args.flag("report");
                let mut after = Vec::new();
                for id in args.option("after")?.iter().flat_map(|ids| ids.split(',')) {
                    let id = id.trim().trim_start_matches('#');
                    let id = id
                        .parse()
                        .map_err(|_| "Give --after unit numbers, such as 1,2.")?;
                    if !after.contains(&id) {
                        after.push(id);
                    }
                }
                let name = args.title("a short name")?;
                let task = args.text("its concrete outcome")?;
                let unit = Task::new(name, task, verify, report, after);
                let named =
                    |u: &Option<Task>| u.as_ref().is_some_and(|u| u.title() == unit.title());
                let at = (self.units.iter().position(named)).unwrap_or(self.units.len());
                self.units.resize(self.units.len().max(at + 1), None);
                self.units[at] = Some(unit);
                self.changed(format!("Unit {} saved.", at + 1))
            }
            "drop" => {
                let at = args.number("the unit’s number", self.units.len())?;
                if self.units[at - 1].take().is_none() {
                    return Err(format!("Unit {at} is taken out already."));
                }
                let units = self.units.iter().enumerate();
                let after: Vec<_> = units
                    .filter(|(_, u)| u.as_ref().is_some_and(|u| u.after(at)))
                    .map(|(i, _)| (i + 1).to_string())
                    .collect();
                let after = match after.is_empty() {
                    true => String::new(),
                    false => format!(
                        " Give unit {} again without it: it was to come after.",
                        after.join(", ")
                    ),
                };
                self.changed(format!("Unit {at} is taken out.{after}"))
            }
            "estimate" => {
                let minutes = "whole minutes from 1 to 1440";
                let low = args.number(minutes, 1440)? as u32;
                let high = args.number(minutes, 1440)? as u32;
                if low > high {
                    return Err("Give the lower number first.".into());
                }
                self.estimate = Some([low, high]);
                Ok("Estimate saved.".into())
            }
            "ready" => {
                if self.spec.is_empty() {
                    return Err("Give the spec first, with sc plan spec.".into());
                }
                units::schedule(&units::numbered(&self.units)?, self.limit)?;
                self.reason = args.next().unwrap_or_default();
                self.feasible = Some(true);
                Ok("Marked: ready. DEV starts when your turn ends.".into())
            }
            "blocked" => {
                self.reason = args.text("the blocker and a useful next step")?;
                self.feasible = Some(false);
                Ok("Marked: blocked. DEV does not start.".into())
            }
            other => Err(format!("sc plan has no “{other}”.")),
        }
    }

    fn land<'a>(&'a mut self, db: &'a mut PgConnection, run: Uuid) -> Landing<'a> {
        Box::pin(async move {
            if !self.gave {
                return Ok(Ok(String::new()));
            }
            let has = sqlx::query_scalar::<_, bool>(
                "SELECT btrim(f.criteria)<>'' FROM runs r LEFT JOIN runs p ON p.id=r.parent_run
                 JOIN features f ON f.id=coalesce(p.feature_id,r.feature_id) WHERE r.id=$1",
            )
            .bind(run)
            .fetch_optional(db)
            .await?;
            Ok(Ok(match has {
                Some(true) => "The card has criteria and keeps them: yours go into the spec only.",
                Some(false) if self.criteria.len() > planner_records::CARD => {
                    "They are too long for the card, which gets the start of them. The spec has them whole."
                }
                _ => "",
            }
            .into()))
        })
    }

    fn missing(&self) -> Option<String> {
        self.feasible.is_none().then(|| {
            "You have not marked the plan: give the spec with sc plan spec, then sc plan ready, or sc plan blocked with the reason.".into()
        })
    }

    fn given(&self) -> String {
        let mut parts = Vec::new();
        if !self.spec.is_empty() {
            parts.push(format!("the spec {}", json!(self.spec)));
        }
        if !self.criteria.is_empty() {
            parts.push("the criteria".into());
        }
        for (i, unit) in self.units.iter().enumerate() {
            if let Some(unit) = unit {
                parts.push(format!("unit {} {}", i + 1, unit.title()));
            }
        }
        if let Some(ready) = self.feasible {
            parts.push(if ready { "ready" } else { "blocked" }.into());
        }
        parts.join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_ready_only_when_its_parts_fit() {
        let mut plan = Draft::new(3);
        let mut mark =
            |words: &[&str]| plan.take(&mut Args::new(words.iter().map(|w| w.to_string())));
        assert!(mark(&["ready"]).is_err());
        assert!(mark(&["spec", "spec.md"]).is_err());
        mark(&["spec", "# Add two numbers"]).unwrap();
        mark(&["unit", "Build", "Add them", "--after", "2"]).unwrap();
        assert!(mark(&["ready"]).unwrap_err().contains("not there"));
        mark(&["unit", "Look", "Trace it", "--report", "--after", "1"]).unwrap();
        assert!(mark(&["ready"]).unwrap_err().contains("circle"));
        assert!(mark(&["unit", "Look", "Trace it", "--after", "x"]).is_err());
        mark(&["unit", "Look", "Trace it", "--report"]).unwrap();
        assert!(mark(&["estimate", "9", "2"]).is_err());
        mark(&["estimate", "2", "9"]).unwrap();
        mark(&["ready", "Go"]).unwrap();
        // A change after that needs the word again.
        assert!(mark(&["drop", "2"]).unwrap().contains("ready again"));
        assert!(plan.missing().is_some());
        // The rest keep their numbers, also when several go at once.
        let mut mark =
            |words: &[&str]| plan.take(&mut Args::new(words.iter().map(|w| w.to_string())));
        mark(&["unit", "Build", "Add them"]).unwrap();
        mark(&["unit", "Export", "Write it", "--after", "1"]).unwrap();
        mark(&["unit", "Print", "Print it", "--after", "3"]).unwrap();
        assert!(mark(&["drop", "2"]).is_err());
        assert!(mark(&["drop", "3"]).unwrap().contains("unit 4 again"));
        assert!(
            mark(&["ready"])
                .unwrap_err()
                .contains("Unit 4 comes after unit 3")
        );
        mark(&["unit", "Print", "Print it", "--after", "1"]).unwrap();
        mark(&["ready"]).unwrap();
        let left = units::numbered(&plan.units).unwrap();
        assert!(left.len() == 2 && left[1].title() == "Print" && left[1].after(1));
    }
}
