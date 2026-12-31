//! YOLO: a sprint or mini-sprint the person launched to be delivered without
//! stopping to discuss. Every model step is told to decide open points itself
//! and to declare each choice as a liberty; the host stores them per step.
//! Before the work settles, one cheap read-only step on the project's Quick
//! fix REV preset checks the declared liberties against the final diff, and
//! the person sees one "Liberties taken" section. A sprint with one branch
//! checks what its units declared together with its own, once.
//!
//! Reviewed work without YOLO uses the same block for the choices a step made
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

/// Every model step of YOLO work starts with this.
pub(crate) const GUIDANCE: &str = "YOLO is on for this work: the person asked the team to deliver without stopping to discuss. Commands are not held for approval. When something is unclear, blocked or missing, decide the way the person has decided before and continue. Note each such choice as a liberty: what you assumed or changed beyond the request, where, why, the decision you leaned on if any, and how far it varies from the spec (none, small or large, and how). These limits do not move: never ask for, read or handle a credential, key or token; frozen specs, published decisions and merge approval stay as they are. End your reply with a fenced block tagged liberties holding a JSON array, before any question line, for example:\n```liberties\n[{\"what\":\"Rounded totals to cents\",\"where\":\"calculator.py\",\"why\":\"The request did not say\",\"decision\":\"\",\"variance\":\"small: rounding is open in the spec\"}]\n```\nUse [] when you took none.\n";

/// The question convention of YOLO work: only a credential the person must
/// enter stops it.
pub(crate) const QUESTION: &str = "Do not stop to ask the person. Only if the work truly needs a sign-in, key or other credential that only the person can enter, finish everything else first, then end the final reply with one standalone line starting \"Question for you:\" that asks them to enter it. Never ask them to paste it to you.\n";

/// The same for work that can ask (`questions`).
const SIGN_IN: &str = "If the work truly needs a sign-in, key or other credential that only the person can enter, finish everything else first, then end the final reply with one standalone line starting \"Question for you:\" that asks them to enter it. Use that line for nothing else, and never ask them to paste it to you.\n";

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

/// Take every ```liberties block out of a final reply. None when the reply
/// has none; a block that does not parse counts as none declared.
pub(crate) fn take(answer: &mut String) -> Option<Vec<Liberty>> {
    let mut kept = Vec::new();
    let mut found = None::<Vec<Liberty>>;
    let mut block: Option<Vec<&str>> = None;
    for line in answer.lines() {
        let trimmed = line.trim();
        if let Some(lines) = block.as_mut() {
            if trimmed == "```" {
                let items =
                    serde_json::from_str::<Vec<Value>>(&lines.join("\n")).unwrap_or_default();
                let list = found.get_or_insert_with(Vec::new);
                for item in items {
                    if let Ok(l) = serde_json::from_value::<Liberty>(item)
                        && !l.what.trim().is_empty()
                        && list.len() < PER_STEP
                    {
                        list.push(Liberty {
                            what: clip(&l.what),
                            place: clip(&l.place),
                            why: clip(&l.why),
                            decision: clip(&l.decision),
                            variance: clip(&l.variance),
                        });
                    }
                }
                block = None;
            } else {
                lines.push(line);
            }
            continue;
        }
        if trimmed == "```liberties" {
            block = Some(Vec::new());
            continue;
        }
        kept.push(line);
    }
    // An unfinished block is prose, not a declaration.
    if let Some(lines) = block {
        kept.push("```liberties");
        kept.extend(lines);
    }
    if found.is_some() {
        *answer = kept.join("\n").trim_end().to_owned();
    }
    found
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

/// What the check step answers.
#[derive(Deserialize)]
struct Verdicts {
    #[serde(default)]
    items: Vec<Verdict>,
    #[serde(default)]
    undeclared: Vec<Liberty>,
}

#[derive(Deserialize)]
struct Verdict {
    id: usize,
    /// confirmed or not_found
    mark: String,
    #[serde(default)]
    note: String,
}

impl Plan {
    /// The one thing a step of this work still stops for.
    pub(crate) fn question(&self) -> &'static str {
        if self.yolo { QUESTION } else { SIGN_IN }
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
    /// Keep the liberties a step's final reply declared, on its own row.
    pub(super) async fn keep_liberties(&self, answer: &mut String) -> Result<()> {
        let Some(list) = take(answer) else {
            return Ok(());
        };
        if let Some(step) = self.step {
            sqlx::query("UPDATE runs SET liberties=$2 WHERE id=$1")
                .bind(step)
                .bind(Json(&list))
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
{records}{research}The team delivered this work without stopping to ask and declared the liberties it took: choices beyond the request. Mark each one confirmed when the final change shows it, or not_found, with a short note. Then list anything material in the change that goes beyond the request and was not declared, with where it is. Routine implementation detail, tests and formatting do not count. One pass is enough.
Request: {request}
Declared liberties: {claimed}
Final change from base {base} (complete in changes.patch, code in candidate/):
{diff}
Return one JSON object:
{{"items":[{{"id":1,"mark":"confirmed","note":"…"}}],"undeclared":[{{"what":"…","where":"…","why":"…"}}]}}"#,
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
        let phase = Phase::Review {
            candidate: &candidate,
            repair: None,
            receipt: None,
            proofs: None,
        };
        let result = jobs::dispatch(self.app, self.id, self.login, job, phase, stop).await?;
        self.record(job, "liberties", &result, None).await?;
        let verdicts = decode::<Verdicts>(&result.answer)
            .context("The checker did not return a usable answer.")?;
        let mut items: Vec<Item> = declared.to_vec();
        for v in verdicts.items {
            if v.id == 0 || v.id > CHECKED || !matches!(v.mark.as_str(), "confirmed" | "not_found")
            {
                continue;
            }
            if let Some(item) = items.get_mut(v.id - 1) {
                item.mark = v.mark;
                item.note = clip(&v.note);
            }
        }
        items.extend(
            verdicts
                .undeclared
                .into_iter()
                .filter(|l| !l.what.trim().is_empty())
                .take(UNDECLARED)
                .map(|l| Item {
                    what: clip(&l.what),
                    place: clip(&l.place),
                    why: clip(&l.why),
                    decision: String::new(),
                    variance: String::new(),
                    by: "Found in the code".into(),
                    mark: "undeclared".into(),
                    note: String::new(),
                }),
        );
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

    #[test]
    fn a_block_leaves_the_reply_and_becomes_liberties() {
        let mut answer = "Fixed it.\n```liberties\n[{\"what\":\"Rounded to cents\",\"where\":\"calc.py\",\"why\":\"unsaid\"},{\"what\":\" \"},7]\n```\nQuestion for you: enter the key".to_owned();
        let list = take(&mut answer).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].place, "calc.py");
        assert_eq!(answer, "Fixed it.\nQuestion for you: enter the key");
        assert_eq!(
            crate::checkin::question(&answer).as_deref(),
            Some("enter the key")
        );
        let mut plain = "No block here.\n```json\n{}\n```".to_owned();
        assert!(take(&mut plain).is_none() && plain.ends_with("```"));
        let mut broken = "x\n```liberties\nnot json\n```".to_owned();
        assert_eq!(take(&mut broken), Some(Vec::new()));
        let mut open = "x\n```liberties\n[".to_owned();
        assert!(take(&mut open).is_none());
        let mut long = format!("```liberties\n[{{\"what\":\"{}\"}}]\n```", "a".repeat(900));
        assert_eq!(take(&mut long).unwrap()[0].what.chars().count(), FIELD);
    }
}
