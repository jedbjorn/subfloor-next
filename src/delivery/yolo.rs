//! YOLO: a sprint or mini-sprint the person launched to be delivered without
//! stopping to discuss. Every model step is told to decide open points itself
//! and to declare each choice as a liberty; the host stores them per step.
//! Before the work settles, one cheap read-only step on the project's Quick
//! fix REV preset checks the declared liberties against the final diff, and
//! the person sees one "Liberties taken" section. A sprint with one branch
//! checks what its units declared together with its own, once.
//!
//! Reviewed work without YOLO marks the same way the choices a step made
//! after the person missed its question (`questions::after_step`). No check runs
//! for those: the section says so.
//!
//! What does not move: credentials (a needed sign-in or key still goes to
//! Check in), merge approval, frozen specs and published decisions, and REV's
//! independent bar. Harness command access does move: a YOLO step runs with
//! full command access whatever the project's setting (`active`).
//!
//! Review check-ins: the setting is the person's "go" given in advance for
//! the round-5 style check-ins (each recorded as a liberty); from the point where
//! the spec is the likely problem (`escalation::SPEC_ROUNDS`) PLN corrects the
//! spec and the work goes on (`respec`).
use super::*;
use crate::marks::{Args, Grant, Mark};

/// Every model step of YOLO work starts with this.
pub(crate) const GUIDANCE: &str = "YOLO is on for this work: the person asked the team to deliver without stopping to discuss. Commands are not held for approval. When something is unclear, blocked or missing, decide the way the person has decided before and continue. Mark each such choice as a liberty: sc liberty took \"WHAT YOU ASSUMED OR CHANGED BEYOND THE REQUEST\" --where FILE --why \"WHY\" --decision \"THE DECISION YOU LEANED ON\" --variance \"none, small or large, and how it varies from the spec\". These limits do not move: never ask for, read or handle a credential, key or token; frozen specs, published decisions and merge approval stay as they are.\n";

/// The one thing YOLO work stops for: a credential the person must enter.
const STOP: &str = "Do not stop to ask the person. Only if the work truly needs a sign-in, key or other credential that only the person can enter, finish everything else first, then run sc work stop \"WHAT THEY MUST ENTER\". Never ask them to paste it to you.\n";

/// The same for work that can ask (`questions`).
const SIGN_IN: &str = "If the work truly needs a sign-in, key or other credential that only the person can enter, finish everything else first, then run sc work stop \"WHAT THEY MUST ENTER\". Use it for nothing else, and never ask them to paste it to you.\n";

/// REV's note: YOLO removes the stopping, not the bar.
pub(crate) const REVIEW: &str = "YOLO is on for this work: the team decides open points itself and lists the liberties it took. That does not lower your bar.\n";

/// HOOK (launch by agent): a role that launches a sprint or mini-sprint for
/// the person from chat adds this to its launch guidance. Today no role
/// launches work itself (the person uses Start sprint or Build options); the
/// agent-opened launch form sets `yolo` on the launch from this judgment.
#[allow(dead_code)]
pub(crate) const OFFER: &str = "A sprint or mini-sprint can run in YOLO: the team delivers without stopping to discuss, decides open points itself and ends with a checked list of the liberties it took. Turn it on when the person says to just deliver (\"yolo\", \"just get it done\", \"don't ask me\"). Offer it in one line when the work is well understood and the person wants it done rather than discussed. Never for work that needs a sign-in or key they have not entered yet.\n";

/// Liberties per step, and the size of each field, the host keeps.
const PER_STEP: usize = 20;
const FIELD: usize = 400;
/// What the check step reads: at most this many liberties, and this much of
/// the final diff inline (the whole patch is in changes.patch).
const CHECKED: usize = 40;
const INLINE_DIFF: usize = 48 * 1024;
const UNDECLARED: usize = 10;

/// Whether this run, an envelope or one of its steps, is YOLO work. False
/// for everything else. Read from the record, so a restart sees it too.
///
/// Harness command access: `jobs::execute` passes this to
/// `commands::effective` as `force_full`, so YOLO work runs with Full access.
pub(crate) async fn active<'e>(db: impl sqlx::PgExecutor<'e>, run: Uuid) -> Result<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT coalesce((e.delivery->>'yolo')::boolean,false) FROM runs r
         JOIN runs e ON e.id=coalesce(r.parent_run,r.id) WHERE r.id=$1",
    )
    .bind(run)
    .fetch_optional(db)
    .await?
    .unwrap_or(false))
}

/// One liberty a step declared.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Liberty {
    pub(crate) what: String,
    #[serde(default, rename = "where")]
    pub(crate) place: String,
    #[serde(default)]
    pub(crate) why: String,
    /// The person's past decision it leaned on.
    #[serde(default)]
    pub(crate) decision: String,
    /// How far it varies from the spec, in the agent's words.
    #[serde(default)]
    pub(crate) variance: String,
}

fn clip(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= FIELD {
        return text;
    }
    let mut out: String = text.chars().take(FIELD - 1).collect();
    out.push('…');
    out
}

/// A text of an agent on one line, or how much too long it is.
fn field(text: Option<String>, what: &str) -> Result<String, String> {
    let text = text.unwrap_or_default();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::receipt::fits(&text, FIELD, what)?;
    Ok(text)
}

/// The liberties of one step, marked with `sc liberty`. Each keeps its
/// number: a dropped one leaves its place empty.
#[derive(Serialize, Deserialize, Default)]
pub(super) struct Took(Vec<Option<Liberty>>);

impl Mark for Took {
    const WORD: &'static str = "liberty";
    const HELP: &'static str = r#"sc liberty took "WHAT YOU CHOSE"
  --where FILE --why "WHY"
  --decision "THE PERSON'S DECISION YOU LEANED ON"
  --variance "none, small or large, and how it varies from the spec"
sc liberty drop NUMBER"#;
    const BESIDE: bool = true;

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        match args.text("what to mark")?.as_str() {
            "took" => {
                let mut option =
                    |name| (args.option(name)).and_then(|text| field(text, &format!("--{name}")));
                let mut liberty = Liberty {
                    what: String::new(),
                    place: option("where")?,
                    why: option("why")?,
                    decision: option("decision")?,
                    variance: option("variance")?,
                };
                liberty.what = field(Some(args.text("what you chose")?), "what you chose")?;
                let same = |l: &Option<Liberty>| l.as_ref().is_some_and(|l| l.what == liberty.what);
                let at = self.0.iter().position(same).unwrap_or(self.0.len());
                if at == self.0.len() && self.0.iter().flatten().count() == PER_STEP {
                    return Err(format!(
                        "{PER_STEP} is the most. Drop one that matters less."
                    ));
                }
                self.0.resize(self.0.len().max(at + 1), None);
                self.0[at] = Some(liberty);
                Ok(format!("Liberty {} saved.", at + 1))
            }
            "drop" => {
                let at = args.number("the liberty’s number", self.0.len())?;
                match self.0[at - 1].take() {
                    Some(liberty) => Ok(format!("Liberty {at} dropped: {}", liberty.what)),
                    None => Err(format!("Liberty {at} is dropped already.")),
                }
            }
            other => Err(format!("sc liberty has no “{other}”.")),
        }
    }

    fn given(&self) -> String {
        let took = self.0.iter().enumerate();
        took.filter_map(|(i, l)| Some(format!("{} {}", i + 1, l.as_ref()?.what)))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// One line of the "Liberties taken" section.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Item {
    pub(crate) what: String,
    #[serde(default, rename = "where", skip_serializing_if = "String::is_empty")]
    pub(crate) place: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) why: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) decision: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) variance: String,
    /// The step that declared it: "PLN planning", "DEV unit 2"… or "Host".
    pub(crate) by: String,
    /// confirmed, not_found, undeclared, unchecked or host
    pub(crate) mark: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) note: String,
}

/// The work's liberties, as the person sees them at the end.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Report {
    /// The check ran and its answer was used.
    pub(crate) checked: bool,
    /// Why the check did not run, in a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) skipped: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) checker: Option<Lead>,
    pub(crate) items: Vec<Item>,
}

/// What the check step marks with `sc liberties`.
#[derive(Serialize, Deserialize)]
struct Verdicts {
    /// One for each declared liberty, by number.
    items: Vec<Option<Verdict>>,
    undeclared: Vec<Liberty>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Verdict {
    /// confirmed or not_found
    mark: String,
    note: String,
}

impl Mark for Verdicts {
    const WORD: &'static str = "liberties";
    const HELP: &'static str = r#"sc liberties confirmed NUMBER "NOTE"   the final change shows it
sc liberties missing NUMBER "NOTE"     it does not
sc liberties undeclared "WHAT" --where FILE --why "WHY"
Mark every declared liberty. Marking one again replaces it."#;

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        match args.text("what to mark")?.as_str() {
            word @ ("confirmed" | "missing") => {
                let at = args.number("the liberty’s number", self.items.len())?;
                self.items[at - 1] = Some(Verdict {
                    mark: if word == "missing" { "not_found" } else { word }.into(),
                    note: field(args.next(), "the note")?,
                });
                Ok(self.missing().unwrap_or("All are marked.".into()))
            }
            "undeclared" => {
                let place = field(args.option("where")?, "--where")?;
                let why = field(args.option("why")?, "--why")?;
                let what = field(Some(args.text("what was not declared")?), "it")?;
                self.undeclared.retain(|l| l.what != what);
                if self.undeclared.len() == UNDECLARED {
                    return Err(format!("{UNDECLARED} is the most."));
                }
                self.undeclared.push(Liberty {
                    what,
                    place,
                    why,
                    decision: String::new(),
                    variance: String::new(),
                });
                Ok("Saved.".into())
            }
            other => Err(format!("sc liberties has no “{other}”.")),
        }
    }

    fn missing(&self) -> Option<String> {
        let items = self.items.iter().enumerate();
        let open: Vec<_> = items
            .filter(|(_, v)| v.is_none())
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        (!open.is_empty()).then(|| {
            format!(
                "Not marked yet: liberty {}. Use sc liberties confirmed or missing.",
                open.join(", ")
            )
        })
    }

    fn whole(&self) -> bool {
        !self.items.is_empty() && self.missing().is_none()
    }
}

impl Plan {
    /// What a DEV step marks beside its message, and the one thing this
    /// work still stops for. Nothing on a Dependabot PR (`work_marks`).
    pub(crate) fn marking(&self) -> String {
        match self.bot_pr {
            Some(_) => String::new(),
            None => format!("{}{}", work::TESTED, if self.yolo { STOP } else { SIGN_IN }),
        }
    }

    /// The YOLO instructions a model step adds, if any.
    pub(crate) fn yolo_guidance(&self) -> &'static str {
        if self.yolo { GUIDANCE } else { "" }
    }

    /// The check is the last step before YOLO work settles or concludes.
    pub(crate) fn liberty_due(&self) -> bool {
        self.yolo && self.liberties.is_none() && !self.rounds.is_empty() && !self.lands()
    }

    /// Liberties the host took for the person: review check-ins continued.
    fn host_items(&self) -> Vec<Item> {
        self.escalations
            .iter()
            .filter(|e| e.auto)
            .map(|e| Item {
                what: if e.corrected {
                    format!(
                        "PLN corrected the spec after round {} of review, without asking you.",
                        e.round
                    )
                } else {
                    format!(
                        "Kept going after round {} of review without approval, without asking you.",
                        e.round
                    )
                },
                place: String::new(),
                why: if let Some(made) = e
                    .corrected
                    .then(|| self.respecs.iter().find(|r| r.round == e.round))
                    .flatten()
                {
                    clip(&made.changes)
                } else if e.objections.is_empty() {
                    String::new()
                } else {
                    clip(&format!("REV still objected: {}", e.objections))
                },
                decision: String::new(),
                variance: String::new(),
                by: "Host".into(),
                mark: "host".into(),
                note: String::new(),
            })
            .collect()
    }
}

/// Every liberty the steps of this work declared, in step order, with those
/// of the units that landed on its branch.
async fn declared<'e>(db: impl sqlx::PgExecutor<'e>, run: Uuid) -> sqlx::Result<Vec<Item>> {
    type Row = (
        String,
        Option<i32>,
        Option<i32>,
        Option<i32>,
        Json<Vec<Liberty>>,
    );
    let rows = sqlx::query_as::<_, Row>(
        "SELECT s.step,s.step_round,w.unit,l.unit,s.liberties FROM runs s
         LEFT JOIN work_items w ON w.id=s.item_id
         LEFT JOIN work_items l ON l.run_id=$1 AND l.unit_run=s.parent_run AND l.landed IS NOT NULL
         WHERE s.parent_run IN (SELECT $1 UNION ALL
               SELECT unit_run FROM work_items WHERE run_id=$1 AND landed IS NOT NULL)
           AND s.liberties IS NOT NULL ORDER BY s.created_at,s.id",
    )
    .bind(run)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .flat_map(|(step, round, unit, landed, list)| {
            let mut by = step_label(&step, round, unit);
            if let Some(unit) = landed {
                by = format!("Unit {unit} · {by}");
            }
            list.0.into_iter().map(move |l| Item {
                what: l.what,
                place: l.place,
                why: l.why,
                decision: l.decision,
                variance: l.variance,
                by: by.clone(),
                mark: "unchecked".into(),
                note: String::new(),
            })
        })
        .collect())
}

/// The report without a check: the work ended, or the person stopped it,
/// before the check could run.
pub(super) async fn unchecked<'e>(
    db: impl sqlx::PgExecutor<'e>,
    run: Uuid,
    plan: &Plan,
    why: &str,
) -> sqlx::Result<Report> {
    let mut items = declared(db, run).await?;
    items.extend(plan.host_items());
    Ok(Report {
        checked: false,
        skipped: Some(why.into()),
        checker: None,
        items,
    })
}

/// What reviewed work without YOLO decided after the person missed a
/// question. None when it decided nothing alone.
pub(super) async fn decided<'e>(
    db: impl sqlx::PgExecutor<'e>,
    run: Uuid,
) -> sqlx::Result<Option<Report>> {
    let items = declared(db, run).await?;
    Ok((!items.is_empty()).then(|| Report {
        checked: false,
        skipped: Some("Decided without your answer. Not checked against the code.".into()),
        checker: None,
        items,
    }))
}

/// Labels a step row for the report.
fn step_label(step: &str, round: Option<i32>, unit: Option<i32>) -> String {
    Next::from_row(step, round, unit).map_or_else(|| step.to_owned(), |n| n.label())
}

impl Sprint<'_> {
    /// Keep the liberties this step marked, on its own row.
    pub(super) async fn keep_liberties(&self, marks: &Grant) -> Result<()> {
        if let Some(step) = self.step.filter(|_| marks.marks::<Took>()) {
            let took: Took = marks.read().await?;
            sqlx::query("UPDATE runs SET liberties=$2 WHERE id=$1 AND $2<>'[]'")
                .bind(step)
                .bind(Json(took.0.iter().flatten().collect::<Vec<_>>()))
                .execute(&self.app.db)
                .await?;
        }
        Ok(())
    }

    async fn declared(&self) -> Result<Vec<Item>> {
        Ok(declared(&self.app.db, self.id).await?)
    }

    /// The report without a check, for work that ended before one could run.
    pub(super) async fn unchecked_report(&self, why: &str) -> Result<Report> {
        Ok(unchecked(&self.app.db, self.id, &self.plan, why).await?)
    }

    /// The check step: one read-only turn on the Quick fix REV preset. Any
    /// failure, a usage limit included, leaves a report that says the check
    /// did not run; it never stops the delivery.
    pub(super) async fn liberty_step(
        &mut self,
        job: &mut Job,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        self.save(
            "liberties",
            "Checking the liberties taken against the code",
            None,
        )
        .await?;
        let declared = self.declared().await?;
        let report = match self.check(job, &declared, stop).await {
            Ok(report) => report,
            Err(error) => {
                let reason = crate::vault::scrub::scrub_owned(format!("{error:#}"));
                let line: String = reason
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(200)
                    .collect();
                self.unchecked_report(&format!("The check did not run: {line}"))
                    .await?
            }
        };
        // The step's model turn is over: a limit after this point is no
        // reason to pause the work.
        self.at = None;
        self.plan.liberties = Some(report);
        self.save("liberties", "Liberties checked", None).await
    }

    /// The checker: the person's Quick fix REV preset, else the reviewer or
    /// the first default model behind it that can work now.
    async fn checker(&self, job: &Job) -> Result<Lead> {
        let project = sqlx::query_scalar::<_, Uuid>(
            "SELECT c.project_id FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=$1",
        )
        .bind(self.id)
        .fetch_one(&self.app.db)
        .await?;
        let saved = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM effective_presets WHERE project_id=$1 AND login=$2
               AND role='REV' AND workload='quick')",
        )
        .bind(project)
        .bind(self.login)
        .fetch_one(&self.app.db)
        .await?;
        if saved {
            let mut tx = self.app.db.begin().await?;
            let quick = models::Selection::preset("quick");
            let chosen = models::select(
                self.app,
                &mut tx,
                project,
                self.login,
                "REV",
                None,
                Some(&quick),
            )
            .await;
            tx.rollback().await?;
            if let Ok((lead, _, _)) = chosen
                && self.plan.limited(&lead).is_none()
                && models::defaults::reachable(self.app, self.login, job.profile.as_deref(), &lead)
                    .await
            {
                return Ok(lead);
            }
        }
        let behind = self.plan.fallback.iter().flat_map(|f| f.leads());
        for lead in std::iter::once(&self.plan.reviewer).chain(behind) {
            if self.plan.limited(lead).is_none()
                && models::defaults::reachable(self.app, self.login, job.profile.as_deref(), lead)
                    .await
            {
                return Ok(lead.clone());
            }
        }
        Ok(self.plan.reviewer.clone())
    }

    async fn check(
        &mut self,
        job: &mut Job,
        declared: &[Item],
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Report> {
        let last = self
            .plan
            .rounds
            .len()
            .checked_sub(1)
            .context("Nothing to check.")?;
        let candidate = self.saved_candidate(last).await?;
        let lead = self.checker(job).await?;
        select(self, job, "review", lead.clone()).await?;
        let claimed: Vec<_> = declared
            .iter()
            .take(CHECKED)
            .enumerate()
            .map(|(i, l)| json!({"id":i + 1,"what":l.what,"where":l.place,"why":l.why,"by":l.by}))
            .collect();
        let diff = if candidate.diff.len() <= INLINE_DIFF {
            candidate.diff.clone()
        } else {
            let keep = candidate.diff.floor_char_boundary(INLINE_DIFF);
            format!(
                "{}\n… [clipped at 48 KiB of {} KiB; read changes.patch for the rest]",
                &candidate.diff[..keep],
                candidate.diff.len() / 1024
            )
        };
        job.prompt = format!(
            r#"Subfloor. Role REV. Liberty check.
{bounds}
{records}{research}The team delivered this work without stopping to ask and declared the liberties it took: choices beyond the request. Mark each one by its id: sc liberties confirmed 1 "NOTE" when the final change shows it, else sc liberties missing 1 "NOTE". Then mark with sc liberties undeclared "WHAT" --where FILE --why "WHY" anything material in the change that goes beyond the request and was not declared. Routine implementation detail, tests and formatting do not count. One pass is enough.
Request: {request}
Declared liberties: {claimed}
Final change from base {base} (complete in changes.patch, code in candidate/):
{diff}
End your turn with a line on what you found."#,
            bounds = bounds(job),
            // The project records tool comes with the step: say how to use it.
            records = if self.records {
                crate::records::READ_GUIDANCE
            } else {
                ""
            },
            research = crate::research::GUIDANCE,
            request = json!(self.request.chars().take(4096).collect::<String>()),
            claimed = json!(claimed),
            base = candidate.base,
        );
        self.begin(job, "REV", None, "liberties", last, None)
            .await?;
        let turn = marked::Turn {
            seat: "REV",
            usage: "liberties",
            again: 0,
            candidate: &candidate,
            repair: None,
            round: None,
            reason: None,
            accept: None,
        };
        let mark = Verdicts {
            items: vec![None; claimed.len()],
            undeclared: Vec::new(),
        };
        let done = Box::pin(self.marked(job, &turn, mark, stop)).await?;
        let (_, verdicts, lead) = done
            .filter(|(_, v, _)| v.missing().is_none())
            .context("REV did not mark every liberty.")?;
        let mut items: Vec<Item> = declared.to_vec();
        for (item, v) in items.iter_mut().zip(verdicts.items.into_iter().flatten()) {
            item.mark = v.mark;
            item.note = v.note;
        }
        items.extend(verdicts.undeclared.into_iter().map(|l| Item {
            what: l.what,
            place: l.place,
            why: l.why,
            decision: String::new(),
            variance: String::new(),
            by: "Found in the code".into(),
            mark: "undeclared".into(),
            note: String::new(),
        }));
        items.extend(self.plan.host_items());
        Ok(Report {
            checked: true,
            skipped: None,
            checker: Some(lead),
            items,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(on: &mut impl Mark, words: &[&str]) -> Result<String, String> {
        on.take(&mut Args::new(words.iter().map(|w| w.to_string())))
    }

    #[test]
    fn liberties_are_marked_one_by_one_and_each_is_checked() {
        let mut took = Took::default();
        mark(
            &mut took,
            &["took", "Rounded  to cents", "--where", "calc.py"],
        )
        .unwrap();
        let long = mark(&mut took, &["took", &"a".repeat(900)]).unwrap_err();
        assert!(long.contains("400 characters. It has 900."));
        mark(&mut took, &["took", "Kept the old name"]).unwrap();
        mark(&mut took, &["took", "Left the log"]).unwrap();
        mark(&mut took, &["took", "Rounded to cents", "--why", "unsaid"]).unwrap();
        let first = took.0[0].clone().unwrap();
        assert!(took.0.len() == 3 && first.why == "unsaid" && first.place.is_empty());
        // Each keeps its number, so two drops in a row take the right ones.
        assert!(mark(&mut took, &["drop", "1"]).unwrap().contains("Rounded"));
        assert!(
            mark(&mut took, &["drop", "2"])
                .unwrap()
                .contains("the old name")
        );
        assert!(mark(&mut took, &["drop", "2"]).is_err());
        assert_eq!(took.given(), "3 Left the log");

        let mut check = Verdicts {
            items: vec![None; 2],
            undeclared: Vec::new(),
        };
        assert!(mark(&mut check, &["confirmed", "3"]).is_err());
        assert!(
            mark(&mut check, &["confirmed", "1"])
                .unwrap()
                .contains("liberty 2")
        );
        mark(&mut check, &["missing", "2", "No such file"]).unwrap();
        assert!(check.missing().is_none());
        assert_eq!(check.items[1].as_ref().unwrap().mark, "not_found");
    }
}
