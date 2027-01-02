//! What REV marks with `sc review` (`marks`).
use super::*;
use crate::marks::{Args, Landing, Mark};
use sqlx::PgConnection;

/// A mark of an earlier version is read too: a new field has a default.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub(in crate::delivery) struct Judgment {
    verdict: Option<Verdict>,
    /// Why there is none, or why the work stops here.
    reason: String,
    findings: Vec<Finding>,
    unrelated: Option<Unrelated>,
    live_check: bool,
    left: Option<String>,
    /// The number the next new finding gets.
    next: usize,
    /// The dev check failed, and REV judges whether this change did it.
    failed: bool,
    /// REV may still say that the person wants a live check.
    live: bool,
    /// REV speaks for the Roadmap card.
    card: bool,
    /// The round's check or Live drive cannot pass, even with --unrelated.
    approval_blocked: bool,
}

/// Whether a round's check and Live drive let an approval advance. A failed
/// check REV judges (`judges`) still passes once approved with --unrelated.
fn approval_checks_ok(
    check: &str,
    maintenance: bool,
    judges: bool,
    live_drive: bool,
    drive_passed: Option<bool>,
) -> bool {
    let check = match check {
        "unavailable" => !maintenance,
        "failed" if judges => true,
        _ => check == "passed",
    };
    check
        && match (live_drive, drive_passed) {
            (false, None) => true,
            (true, Some(passed)) => passed,
            _ => false,
        }
}

impl Judgment {
    pub(super) fn new(plan: &Plan, failed: bool, card: bool) -> Self {
        let earlier = plan.rounds.iter().flat_map(|r| &r.assessment);
        let last = earlier.flat_map(|a| &a.findings).map(|f| f.id).max();
        let approval_blocked = plan.rounds.last().is_some_and(|round| {
            !approval_checks_ok(
                &round.check,
                plan.maintenance_base.is_some(),
                failed,
                plan.live_drive.is_some(),
                round.drive.as_ref().map(|d| d.passed),
            )
        });
        Self {
            next: last.unwrap_or_default() + 1,
            failed,
            live: plan.may_try(plan.rounds.len() - 1) && !plan.wants_live(),
            card,
            approval_blocked,
            ..Self::default()
        }
    }

    /// The review as it was marked. `said` is REV's message, for people.
    pub(super) fn assessment(self, said: &str) -> Assessment {
        // Unmarked it comes here only where the person took the work as it is.
        let accepted = self.verdict.is_none();
        Assessment {
            verdict: self.verdict.unwrap_or(Verdict::Approved),
            accepted,
            evidence: match said.trim() {
                "" => "REV marked this without a message.".into(),
                said => said.to_owned(),
            },
            gaps: self.reason,
            findings: self.findings,
            unrelated: self.unrelated,
            live_check: self.live_check,
            left: self.left,
        }
    }

    fn blocking(&self) -> Vec<String> {
        let blocking = self.findings.iter().filter(|f| f.blocking());
        blocking.map(|f| format!("#{} {}", f.id, f.title)).collect()
    }

    fn decide(&mut self, verdict: Verdict, reason: String) {
        self.verdict = Some(verdict);
        self.reason = reason;
        self.unrelated = None;
        self.live_check = false;
        self.left = None;
    }

    /// A verdict its findings no longer carry is taken back.
    fn settle(&mut self) -> &'static str {
        let fits = match self.verdict {
            Some(Verdict::Approved) => self.blocking().is_empty(),
            Some(Verdict::ChangesRequested) => !self.blocking().is_empty(),
            _ => true,
        };
        if fits {
            return "";
        }
        self.verdict = None;
        " Your verdict no longer fits and is taken back: mark it again."
    }

    fn approve(&mut self, args: &mut Args) -> Result<String, String> {
        if self.approval_blocked {
            return Err("A required check or Live drive did not pass, so approval would stop this work as blocked. To have DEV fix it, give high or medium findings with sc review finding and mark sc review changes. To stop without repair, mark sc review inconclusive, sc review stalled or sc review failed with WHY.".into());
        }
        let live = args.flag("live-check");
        let built = args.flag("built");
        let left = args.option("left")?.map(card::kept).transpose()?;
        let title = args.option("unrelated")?;
        let why = args.option("why")?;
        let open = self.blocking();
        if !open.is_empty() {
            return Err(format!(
                "High and medium findings are open: {}. Ask for changes, or take one back with sc review drop NUMBER.",
                open.join("; ")
            ));
        }
        if live && !self.live {
            return Err("A live check is not open here. Leave out --live-check.".into());
        }
        if self.card && built == left.is_some() {
            return Err(
                "Say whether the card’s whole spec is built now: --built, or --left with what is not."
                    .into(),
            );
        }
        let unrelated = match (title, why) {
            (Some(title), Some(why)) if self.failed => {
                if title.len() > 240 {
                    return Err("Keep --unrelated to 240 bytes.".into());
                }
                Some(Unrelated { title, why })
            }
            (None, None) if !self.failed => None,
            _ if self.failed => {
                return Err("The saved check failed. If this change did not do it, say which test fails with --unrelated and how you know with --why. Else ask for changes.".into());
            }
            _ => return Err("The saved check did not fail. Leave out --unrelated and --why.".into()),
        };
        self.decide(Verdict::Approved, String::new());
        self.unrelated = unrelated;
        self.live_check = live;
        self.left = self.card.then(|| left.unwrap_or_default());
        Ok("Marked: approved.".into())
    }

    fn finding(&mut self, args: &mut Args) -> Result<String, String> {
        let settled = args.flag("settled");
        let again = args.option("again")?;
        let mut paths = Vec::new();
        while let Some(path) = args.option("path")? {
            paths.push(path);
        }
        let severity = match args.text("high, medium, low or note")?.as_str() {
            "high" => Severity::High,
            "medium" => Severity::Medium,
            "low" => Severity::Low,
            "note" => Severity::Note,
            other => return Err(format!("“{other}” is not high, medium, low or note.")),
        };
        let title = args.title("a title")?;
        let body = args.text("what you saw, what it does and the smallest remedy")?;
        if settled && matches!(severity, Severity::High | Severity::Medium) {
            return Err("Only a low or note finding can be settled.".into());
        }
        let id = match again {
            Some(id) => id
                .trim_start_matches('#')
                .parse()
                .ok()
                .filter(|id| (1..self.next).contains(id))
                .ok_or("Name an earlier finding by its number after --again.")?,
            None => {
                self.next += 1;
                self.next - 1
            }
        };
        self.findings.retain(|f| f.id != id);
        self.findings.push(Finding {
            id,
            severity,
            title,
            body,
            paths,
            settled,
        });
        Ok(format!("Finding #{id} saved.{}", self.settle()))
    }
}

impl Mark for Judgment {
    const WORD: &'static str = "review";
    const HELP: &'static str = r#"sc review approve
  --live-check                 the person asked to see it live before it is merged, and you tried it
  --built | --left "TEXT"      the card's whole spec is built now, or what is not
  --unrelated "TEST" --why "TEXT"   the saved check failed, but not from this change
sc review finding high|medium|low|note "TITLE" "WHAT YOU SAW"
  --again NUMBER               the same point as an earlier finding, or a new text for one
  --path FILE                  a file it is about; repeatable
  --settled                    low or note: immaterial, or this work cannot fix it
sc review drop NUMBER          take a finding back
sc review changes              ask DEV to fix the high and medium findings you gave
sc review inconclusive "WHY"   you could not judge it
sc review stalled "WHY"        repairs no longer get anywhere
sc review failed "WHY"         this work should not go on
Marking again replaces what you marked before."#;

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        match args.text("what to mark")?.as_str() {
            "approve" => self.approve(args),
            "finding" => self.finding(args),
            "drop" => {
                let id = args.text("the finding’s number")?;
                let id = id.trim_start_matches('#').parse::<usize>().ok();
                let before = self.findings.len();
                self.findings.retain(|f| Some(f.id) != id);
                if self.findings.len() == before {
                    return Err("There is no finding with that number.".into());
                }
                Ok(format!("Taken back.{}", self.settle()))
            }
            "changes" => {
                let open = self.blocking();
                if open.is_empty() {
                    return Err(
                        "Give what has to change first, with sc review finding high or medium."
                            .into(),
                    );
                }
                self.decide(Verdict::ChangesRequested, String::new());
                Ok(format!(
                    "Marked: changes requested for {}.",
                    open.join("; ")
                ))
            }
            word @ ("inconclusive" | "stalled" | "failed") => {
                let verdict = match word {
                    "stalled" => Verdict::Stalled,
                    "failed" => Verdict::Failed,
                    _ => Verdict::Inconclusive,
                };
                self.decide(verdict, args.text("why")?);
                Ok(format!("Marked: {word}."))
            }
            other => Err(format!("sc review has no “{other}”.")),
        }
    }

    /// Approval is one judgment of all of it: the liberties are marked, and
    /// what the person wants to see live was tried.
    fn land<'a>(&'a mut self, db: &'a mut PgConnection, run: Uuid) -> Landing<'a> {
        Box::pin(async move {
            if self.verdict != Some(Verdict::Approved) {
                return Ok(Ok(String::new()));
            }
            let (marks, plan) = sqlx::query_as::<_, (Value, Json<Plan>)>(
                "SELECT s.marks,r.delivery FROM runs s JOIN runs r ON r.id=s.parent_run WHERE s.id=$1",
            )
            .bind(run)
            .fetch_one(db)
            .await?;
            let open = yolo::Verdicts::unmarked(&marks);
            let live = self.live_check || plan.wants_live();
            let open = open.or_else(|| verify::untried(&marks).filter(|_| live));
            Ok(open.map_or_else(|| Ok(String::new()), Err))
        })
    }

    fn missing(&self) -> Option<String> {
        self.verdict.is_none().then(|| {
            "You have not marked the review: approve it with sc review approve, or give findings and ask for changes with sc review changes.".into()
        })
    }

    fn given(&self) -> String {
        let mut lines: Vec<_> = self.findings.iter().map(Finding::line).collect();
        if let Some(verdict) = self.verdict {
            lines.push(format!(
                "verdict {}",
                json!(verdict).as_str().unwrap_or_default()
            ));
        }
        lines.join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(on: &mut Judgment, words: &[&str]) -> Result<String, String> {
        on.take(&mut Args::new(words.iter().map(|w| w.to_string())))
    }

    #[test]
    fn a_review_is_what_was_marked_and_can_be_marked_again() {
        let mut review = Judgment {
            next: 1,
            ..Judgment::default()
        };
        assert!(review.missing().is_some());
        assert!(mark(&mut review, &["changes"]).is_err());
        assert!(mark(&mut review, &["finding", "bad", "Wrong total", "Doubled."]).is_err());
        mark(&mut review, &["finding", "high", "Wrong total", "Doubled."]).unwrap();
        mark(
            &mut review,
            &["finding", "low", "Old failure", "On base.", "--settled"],
        )
        .unwrap();
        mark(&mut review, &["changes"]).unwrap();
        // Approving past an open finding is refused, with what to do.
        assert!(
            mark(&mut review, &["approve"])
                .unwrap_err()
                .contains("#1 Wrong total")
        );
        assert!(
            mark(&mut review, &["drop", "1"])
                .unwrap()
                .contains("taken back")
        );
        assert!(review.missing().is_some());
        mark(&mut review, &["approve"]).unwrap();
        let done = review.assessment("I read it.");
        assert_eq!(done.verdict, Verdict::Approved);
        assert_eq!(done.evidence, "I read it.");
        assert_eq!(done.flags(), [("Old failure".into(), "On base.".into())]);
    }

    #[test]
    fn a_failed_drive_or_unpassable_check_refuses_approval_at_once() {
        assert!(approval_checks_ok("passed", false, false, true, Some(true)));
        assert!(approval_checks_ok("passed", false, false, false, None));
        assert!(approval_checks_ok("unavailable", false, false, false, None));
        assert!(approval_checks_ok("failed", false, true, true, Some(true)));
        assert!(!approval_checks_ok("unavailable", true, false, false, None));
        assert!(!approval_checks_ok("failed", false, false, true, Some(true)));
        assert!(!approval_checks_ok("passed", false, false, true, Some(false)));
        assert!(!approval_checks_ok("passed", false, false, true, None));

        let mut review = Judgment {
            next: 1,
            approval_blocked: true,
            ..Judgment::default()
        };
        let err = mark(&mut review, &["approve"]).unwrap_err();
        assert!(review.verdict.is_none());
        for name in [
            "Live drive",
            "sc review changes",
            "sc review inconclusive",
            "sc review stalled",
            "sc review failed",
        ] {
            assert!(err.contains(name), "{name} missing in {err}");
        }
        mark(
            &mut review,
            &["finding", "high", "Drive step failed", "Expected 5, saw exit 5."],
        )
        .unwrap();
        mark(&mut review, &["changes"]).unwrap();
        assert_eq!(review.verdict, Some(Verdict::ChangesRequested));

        let mut stopped = Judgment {
            next: 1,
            approval_blocked: true,
            ..Judgment::default()
        };
        mark(&mut stopped, &["inconclusive", "Live drive command missing"]).unwrap();
        assert_eq!(stopped.verdict, Some(Verdict::Inconclusive));
    }

    #[test]
    fn a_mark_of_alpha_37_is_read() {
        let old = json!({"verdict":null,"reason":"","findings":[{"id":1,"severity":"low","title":"Old failure",
            "body":"On base.","settled":true}],"unrelated":null,"live_check":false,"left":null,
            "next":2,"failed":false,"live":true,"card":false});
        let mut review: Judgment = serde_json::from_value(old).unwrap();
        assert!(review.missing().is_some());
        mark(&mut review, &["approve", "--live-check"]).unwrap();
        assert_eq!(review.findings.len(), 1);
    }

    #[test]
    fn a_failed_check_and_an_open_card_need_a_word() {
        let mut review = Judgment {
            next: 4,
            failed: true,
            card: true,
            ..Judgment::default()
        };
        assert!(mark(&mut review, &["approve", "--built"]).is_err());
        let known = ["--unrelated", "Clock test", "--why", "Red on the base too."];
        assert!(mark(&mut review, &[&["approve"][..], &known].concat()).is_err());
        mark(
            &mut review,
            &[&["approve", "--left", "The export"][..], &known].concat(),
        )
        .unwrap();
        assert_eq!(review.left.as_deref(), Some("The export"));
        assert!(mark(&mut review, &["finding", "note", "x", "y", "--again", "4"]).is_err());
        mark(
            &mut review,
            &["finding", "medium", "x", "y", "--again", "3"],
        )
        .unwrap();
        assert!(review.verdict.is_none() && review.findings[0].id == 3);
    }
}
