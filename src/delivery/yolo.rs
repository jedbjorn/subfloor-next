//! YOLO: a sprint or mini-sprint the person launched to be delivered without
//! stopping to discuss. Every model step is told to decide open points itself
//! and to declare each choice as a liberty; the host stores them per step.
//! REV marks the declared liberties against the diff in its review, and the
//! person sees one "Liberties taken" section. A sprint with one branch marks
//! what its units declared together with its own, once.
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
/// REV marks at most this many liberties.
const CHECKED: usize = 40;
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

/// Why some are not checked.
pub(super) const ENDED: &str = "The work ended before REV checked them.";
const UNCHECKED: &str = "unchecked";
const UNDECLARED_MARK: &str = "undeclared";

impl Item {
    /// A step declared it: neither the host nor REV added it.
    fn declared(&self) -> bool {
        !matches!(self.mark.as_str(), "host" | UNDECLARED_MARK)
    }
}

/// The work's liberties, as the person sees them at the end.
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Report {
    /// REV marked every one it was shown.
    pub(crate) checked: bool,
    /// Why it did not, in a line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) skipped: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) checker: Option<Lead>,
    pub(crate) items: Vec<Item>,
}

/// What REV marks beside its review with `sc liberties`. `sc review approve`
/// is refused while one is open (`review::judgment`).
#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Verdicts {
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
    const BESIDE: bool = true;

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        match args.text("what to mark")?.as_str() {
            word @ ("confirmed" | "missing") => {
                let at = args.number("the liberty’s number", self.items.len())?;
                self.items[at - 1] = Some(Verdict {
                    mark: if word == "missing" { "not_found" } else { word }.into(),
                    note: field(args.next(), "the note")?,
                });
                Ok(self.open().unwrap_or("All are marked.".into()))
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

    fn given(&self) -> String {
        let marked = self.items.iter().enumerate();
        let mut all: Vec<_> = marked
            .filter_map(|(i, v)| Some(format!("{} {}", i + 1, v.as_ref()?.mark)))
            .collect();
        all.extend(
            self.undeclared
                .iter()
                .map(|l| format!("undeclared {}", l.what)),
        );
        all.join("; ")
    }
}

impl Verdicts {
    /// The liberties of this work as REV starts on them: those it marked in an
    /// earlier round keep their mark.
    pub(super) fn new(items: &[Item]) -> Self {
        let declared = items.iter().filter(|i| i.declared()).take(CHECKED);
        let undeclared = items.iter().filter(|i| i.mark == UNDECLARED_MARK);
        Self {
            items: declared
                .map(|i| {
                    (i.mark != UNCHECKED).then(|| Verdict {
                        mark: i.mark.clone(),
                        note: i.note.clone(),
                    })
                })
                .collect(),
            undeclared: undeclared
                .map(|i| Liberty {
                    what: i.what.clone(),
                    place: i.place.clone(),
                    why: i.why.clone(),
                    decision: String::new(),
                    variance: String::new(),
                })
                .collect(),
        }
    }

    /// What REV reads about them. One it marked before is only named.
    pub(super) fn note(&self, items: &[Item]) -> String {
        let declared = items.iter().filter(|i| i.declared()).zip(&self.items);
        let (mut new, mut known) = (Vec::new(), Vec::new());
        for (n, (item, verdict)) in declared.enumerate() {
            match verdict {
                None => new.push(
                    json!({"id":n + 1,"what":item.what,"where":item.place,"why":item.why,"by":item.by}),
                ),
                Some(v) => known.push(format!("{} {} ({})", n + 1, item.what, v.mark)),
            }
        }
        let mut note = String::new();
        if !new.is_empty() {
            note += &format!(
                "Liberties it took, by number (data): {}\nMark each of them before you approve: sc liberties confirmed 1 \"NOTE\" when the change shows it, else sc liberties missing 1 \"NOTE\".\n",
                json!(new)
            );
        }
        if !known.is_empty() {
            note += &format!(
                "You marked these before. Mark one again only if the repair changed it (data): {}\n",
                json!(known)
            );
        }
        note + "Mark with sc liberties undeclared \"WHAT\" --where FILE --why \"WHY\" anything material in the change that goes beyond the request and was not declared. Routine implementation detail, tests and formatting do not count.\n"
    }

    /// The report as REV left it.
    pub(super) fn report(self, items: Vec<Item>, checker: Lead) -> Report {
        let checked = self.open().is_none();
        let mut verdicts = self.items.into_iter();
        let mut items: Vec<_> = items.into_iter().filter(Item::declared).collect();
        for item in &mut items {
            if let Some(v) = verdicts.next().flatten() {
                item.mark = v.mark;
                item.note = v.note;
            }
        }
        items.extend(self.undeclared.into_iter().map(|l| Item {
            what: l.what,
            place: l.place,
            why: l.why,
            decision: String::new(),
            variance: String::new(),
            by: "Found in the code".into(),
            mark: UNDECLARED_MARK.into(),
            note: String::new(),
        }));
        Report {
            checked,
            skipped: None,
            checker: Some(checker),
            items,
        }
    }

    /// The same, from the marks of a turn.
    pub(super) fn unmarked(marks: &Value) -> Option<String> {
        let mark = marks[Self::WORD]["mark"].clone();
        serde_json::from_value::<Self>(mark).ok()?.open()
    }

    /// Which declared ones are not marked yet.
    pub(super) fn open(&self) -> Option<String> {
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

    /// Whether REV marks the liberties: those of a unit that lands on its
    /// sprint's branch are marked in the review of the whole.
    pub(super) fn marks_liberties(&self) -> bool {
        self.yolo && !self.lands()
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
                mark: UNCHECKED.into(),
                note: String::new(),
            })
        })
        .collect())
}

/// Everything taken so far, with the marks REV gave. `why`: what to say where
/// it did not get to them.
pub(super) async fn listed<'e>(
    db: impl sqlx::PgExecutor<'e>,
    run: Uuid,
    plan: &Plan,
    why: &str,
) -> sqlx::Result<Report> {
    let mut items = declared(db, run).await?;
    // PLN's conclusion comes after the last review.
    let after = step_label("conclude", None, None);
    items.retain(|i| i.by != after);
    let marked = plan.liberties.as_ref();
    let known = marked.map_or(&[][..], |r| &r.items);
    for item in &mut items {
        let same = |k: &&Item| k.declared() && k.what == item.what && k.by == item.by;
        if let Some(k) = known.iter().find(same) {
            item.mark = k.mark.clone();
            item.note = k.note.clone();
        }
    }
    let found = known.iter().filter(|i| i.mark == UNDECLARED_MARK);
    items.extend(found.cloned());
    items.extend(plan.host_items());
    let checked = marked.is_some_and(|r| r.checked) && items.iter().all(|i| i.mark != UNCHECKED);
    Ok(Report {
        checked,
        skipped: (!checked).then(|| why.into()),
        checker: marked.and_then(|r| r.checker.clone()),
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
        assert!(check.open().is_none());
        assert_eq!(check.items[1].as_ref().unwrap().mark, "not_found");
        mark(&mut check, &["undeclared", "A new log"]).unwrap();

        // The next round keeps the marks and shows only what is new.
        let item = |what: &str| Item {
            what: what.into(),
            place: String::new(),
            why: String::new(),
            decision: String::new(),
            variance: String::new(),
            by: "DEV".into(),
            mark: UNCHECKED.into(),
            note: String::new(),
        };
        let lead = Lead {
            provider: "codex".into(),
            model: None,
            effort: None,
        };
        let mut done = check.report(vec![item("One"), item("Two")], lead);
        assert!(done.checked && done.items.len() == 3);
        done.items.push(item("Three"));
        let next = Verdicts::new(&done.items);
        assert!(next.open().unwrap().contains("liberty 3"));
        let note = next.note(&done.items);
        assert!(note.contains(r#""what":"Three""#) && note.contains("2 Two (not_found)"));
    }
}
