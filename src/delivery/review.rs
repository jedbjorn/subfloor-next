//! REV judges impact, likelihood, sufficient evidence and the value of the
//! next attempt. The host checks authorization, consistency and provenance.
use super::*;

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum Verdict {
    Approved,
    ChangesRequested,
    Stalled,
    Failed,
    Inconclusive,
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Severity {
    Low,
    Medium,
    High,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    severity: Severity,
    title: String,
    body: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Assessment {
    pub(super) verdict: Verdict,
    evidence: String,
    gaps: String,
    findings: Vec<Finding>,
}

impl Assessment {
    pub(super) fn missing(reason: &str) -> Self {
        Self {
            verdict: Verdict::Inconclusive,
            evidence: String::new(),
            gaps: reason.into(),
            findings: Vec::new(),
        }
    }

    pub(super) fn flags(&self) -> Vec<(String, String)> {
        if self.verdict == Verdict::Inconclusive {
            return Vec::new();
        }
        self.findings
            .iter()
            .filter(|item| item.severity == Severity::Low)
            .map(|item| (item.title.clone(), item.body.clone()))
            .collect()
    }

    /// What REV still objects to, in a line or two: the material finding
    /// titles, or the stated gaps when there are none.
    pub(super) fn objections(&self) -> String {
        let titles: Vec<_> = self
            .findings
            .iter()
            .filter(|item| item.severity != Severity::Low)
            .map(|item| item.title.trim())
            .filter(|title| !title.is_empty())
            .collect();
        let text = if titles.is_empty() {
            self.gaps.trim().to_owned()
        } else {
            titles.join("; ")
        };
        text.chars().take(240).collect()
    }

    pub(super) fn corrections(&self) -> Value {
        let findings: Vec<_> = self
            .findings
            .iter()
            .filter(|item| item.severity != Severity::Low)
            .collect();
        json!({"gaps":self.gaps,"findings":findings,"evidence":self.evidence})
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    tree: String,
    verdict: Verdict,
    evidence: String,
    #[serde(default)]
    gaps: String,
    #[serde(default)]
    findings: Vec<Finding>,
}

fn assess(text: &str, tree: &str, legacy: bool) -> Assessment {
    let invalid = || {
        Assessment::missing(
            "REV did not return a valid assessment with evidence for this exact candidate.",
        )
    };
    let Some(reply) = decode::<Reply>(text, 16384) else {
        return invalid();
    };
    // Positional arrays are a valid serde struct encoding, but they omit
    // the field names that identify public issue content. Legacy callers
    // never authorized automatic project flags.
    if !reply.findings.is_empty()
        && (legacy
            || !decode::<Value>(text, 16384).is_some_and(|v| {
                v["findings"]
                    .as_array()
                    .is_some_and(|items| items.iter().all(Value::is_object))
            }))
    {
        return invalid();
    }
    if reply.tree != tree
        || !valid(&reply.evidence)
        || reply.gaps.contains('\0')
        || reply
            .findings
            .iter()
            .any(|f| !valid(&f.title) || f.title.len() > 240 || !valid(&f.body))
    {
        return invalid();
    }
    let blocking = reply
        .findings
        .iter()
        .any(|item| item.severity != Severity::Low);
    let gaps = !reply.gaps.trim().is_empty();
    match reply.verdict {
        Verdict::Approved if blocking || gaps => return invalid(),
        // The original four-key contract defined gaps as actionable major findings.
        Verdict::ChangesRequested
            if !blocking && !(legacy && gaps && reply.findings.is_empty()) =>
        {
            return invalid();
        }
        _ => {}
    }
    Assessment {
        verdict: reply.verdict,
        evidence: reply.evidence,
        gaps: reply.gaps,
        findings: reply.findings,
    }
}

impl Round {
    pub(super) fn proof_guide(&self, job: &Job) -> &'static str {
        match self.drive.as_ref() {
            Some(d) if d.proofs.is_empty() => {
                "Review the Live drive log. No media proof was captured."
            }
            Some(_) if job.provider == "codex" => {
                "See proofs/ for this round's media. To view an image, call inspect_proof with name set to the exact basename only. Distinguish missing or omitted proof from observed behavior."
            }
            Some(_) => {
                "See proofs/ for this round's media. Use Read to inspect images. Distinguish missing or omitted proof from observed behavior."
            }
            None => "",
        }
    }
}

impl Sprint<'_> {
    pub(super) fn evidence(&self, job: &Job, candidate: &Outcome, round: &Round) -> Value {
        let mut evidence = json!({"target":self.target,"command":job.verify,"passed":candidate.verified,
            "verification":round.verification,"live_drive":self.plan.live_drive,"drive":round.drive});
        if !round.checks.is_empty() {
            evidence["checks"] = json!(round.checks);
        }
        evidence
    }

    pub(super) fn independent<'a>(
        &'a self,
        candidate: &'a Outcome,
        repair: Option<&'a str>,
        round: &'a Round,
    ) -> Phase<'a> {
        Phase::Review {
            candidate,
            repair,
            proofs: round.drive.as_ref().map(|receipt| runner::Proofs {
                app: self.app,
                run: self.id,
                round: self.plan.rounds.len(),
                receipt,
            }),
        }
    }

    fn review_prompt(
        &self,
        job: &Job,
        candidate: &Outcome,
        inline: Option<&str>,
        scope: &str,
    ) -> Result<String> {
        let (round, previous) = self.plan.rounds.split_last().context("Missing candidate")?;
        let history:Vec<_>=previous.iter().map(|r|json!({
            "tree":r.tree,"assessment":r.assessment,"check":r.check,"drive_passed":r.drive.as_ref().map(|d|d.passed)
        })).collect();
        let instructions = if previous.is_empty() {
            String::from("This is the first review.")
        } else {
            format!(
                "Inspect repair.patch against the previous findings. The repair_updates_in_order field identifies accepted operator corrections during repair. These are binding requirements. Focus on the original issues, corrections and fix regressions. Do not introduce unrelated scope. Previous judgments: {}",
                json!(history)
            )
        };
        let source = if candidate.diff.is_empty() {
            "The candidate has no source difference from the base. Inspect relevant existing files in candidate/ using a read tool. Confirm an already satisfied requirement only from real code and verification evidence. Do not claim a change or request edits merely to produce a patch."
        } else if round.binary_omitted {
            "Binary payloads are omitted from this text diff. Inspect the listed paths, relevant code in candidate/ and any proof. State this limitation and judge its relevance to the user. Stall if essential proof is unavailable."
        } else {
            ""
        };
        let changes=inline.unwrap_or("The changes exceed the 64 KiB inline limit. The complete patch is on disk. Read changes.patch in ranges using sed or the Read tool (shell output limited to 64 KiB per command). Also inspect repair.patch on rechecks. If the required changes cannot be assessed in full, return inconclusive.");
        let (guide, fields) = if self.plan.legacy {
            (
                "Use the four keys shown. In gaps give actionable major findings for changes_requested. Keep low observations in evidence.",
                "",
            )
        } else if self.plan.maintenance_base.is_some() {
            (
                r#"For changes_requested group all actionable high and medium corrections in findings. Use {"severity":"high","title":"…","body":"…"} per finding with severity high, medium or low. Findings stay in this private review. Use [] for no findings."#,
                r#","findings":[]"#,
            )
        } else {
            (
                r#"For changes_requested group all actionable high and medium corrections in findings. Use {"severity":"high","title":"…","body":"…"} per finding with severity high, medium or low. Low findings automatically open shared project flags. Only put a concise, public issue in a low title (up to 240 bytes) and body. Use a distinct specific title per issue and reuse that title for the same low issue across rounds. Never share private requests, identities, paths to operator files, chat, logs, proofs or secrets. No findings is [] except when asking for fixes."#,
                r#","findings":[]"#,
            )
        };
        Ok(format!(
            r#"Subfloor. Role REV. Fresh independent read-only review.
{guidance}
{yolo}{communication}
{bounds}
Inspect the supplied changes from base {base} and consult candidate/ and changes.patch for additional context. Assess each agreed requirement against concrete observations in code and dev evidence. Identify any missing or unverified behavior. {proofs}
{source}
{instructions}
{allowance} You can stall or fail immediately. A failing check or required interaction precludes approval. Diagnose its impact. Mark missing essential evidence inconclusive or explain why work should stall.
{drive_guidance}{unit_guidance}Agreed requirements: {scope}
Candidate patches: {changes}
Host dev evidence: {evidence}
Return one JSON object within 16 KiB. Copy the tree, choose one verdict (approved, changes_requested, stalled, failed or inconclusive), give evidence and reasons, and state blocking gaps (empty for approval). {guide}
{{"tree":"{tree}","verdict":"…","evidence":"…","gaps":"…"{fields}}}"#,
            drive_guidance = if round.drive.as_ref().is_some_and(|drive| !drive.passed) {
                "Live drive failed on this candidate. For a fixable behavior failure, return changes_requested with grouped high or medium findings and concrete evidence. While automatic repair is on, DEV repairs, then checks, Live drive and independent review repeat. Stall for a real blocker or lack of progress.\n"
            } else {
                ""
            },
            unit_guidance = if self.plan.multi() {
                "Judge the integrated work against the whole assignment. Treat any investigation report as a private observation to verify against the checkout. Never copy private reports into shared project material.\n"
            } else {
                ""
            },
            guidance = include_str!("reviewer.md"),
            yolo = if self.plan.yolo {
                super::yolo::REVIEW
            } else {
                ""
            },
            communication = self.communication(&job.provider),
            bounds = READ_ONLY,
            base = candidate.base,
            proofs = round.proof_guide(job),
            tree = candidate.tree,
            allowance = if self.plan.repairs == 0 {
                String::from(
                    "The operator turned off automatic repair, so a request for changes ends this delivery.",
                )
            } else {
                format!(
                    "This is review round {}. While you request changes, DEV repairs and you review again; the operator is asked whether to continue after {} rounds without approval, then every {} more.",
                    previous.len() + 1,
                    self.plan.review_rounds,
                    super::escalation::AGAIN_AFTER
                )
            },
            evidence = self.evidence(job, candidate, round)
        ))
    }

    pub(super) async fn review(
        &mut self,
        job: &mut Job,
        candidate: &Outcome,
        attempt: usize,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Assessment> {
        let repair = if let Some(prev) = attempt.checked_sub(1) {
            Some(runner::review_diff(job, &self.plan.rounds[prev].tree, &candidate.tree).await?)
        } else {
            None
        };
        let inline = inline_changes(&candidate.diff, repair.as_deref());
        let scope = self.scope().await?;
        // Capacity and login status may change during verification. Apply
        // the captured policy again for every actual review, including fixes.
        self.select_reviewer(job, attempt).await?;
        job.prompt = self.review_prompt(job, candidate, inline.as_deref(), &scope)?;
        self.save(
            "review",
            &format!(
                "Round {} of review · Independent review against the agreed requirements",
                attempt + 1
            ),
            None,
        )
        .await?;
        self.confirm_source().await?;
        let chosen = self.plan.rounds[attempt].route_reason.clone();
        self.begin(job, "REV", None, "review", attempt, chosen.as_deref())
            .await?;
        let round = &self.plan.rounds[attempt];
        let phase = self.independent(candidate, repair.as_deref(), round);
        let role = jobs::dispatch(self.app, self.id, self.login, job, phase, stop).await?;
        let reason = round.route_reason.clone();
        let passed = candidate.verified
            && match (&self.plan.live_drive, &round.drive) {
                (None, None) => true,
                (Some(_), Some(d)) => d.passed,
                _ => false,
            };
        self.record(
            job,
            match attempt {
                0 => "review",
                1 => "recheck",
                _ => "recheck2",
            },
            &role,
            reason.as_deref(),
        )
        .await?;
        runner::confirm_delivery(job, candidate).await?;
        let assessment = assess(&role.answer, &candidate.tree, self.plan.legacy);
        if matches!(assessment.verdict, Verdict::Stalled | Verdict::Failed) {
            return Ok(assessment);
        }
        if candidate.diff.is_empty() && !role.review_read {
            return Ok(Assessment::missing(
                "No source change was made and REV did not inspect the existing implementation.",
            ));
        }
        if inline.is_none() && !role.review_read {
            return Ok(Assessment::missing(
                "The changes exceed 64 KiB and no successful patch read was confirmed. Inspect the patch or review a smaller change.",
            ));
        }
        if !passed && assessment.verdict == Verdict::Approved {
            return Ok(Assessment::missing(
                "The required check or Live drive did not pass. REV approval cannot be accepted.",
            ));
        }
        Ok(assessment)
    }
}
// Include the complete textual change or none of it. Review tools may
// supplement this evidence, but an absent read receipt can never stand in for
// a missing patch. Keep the 2 MiB export budget separate from model input.
pub(super) fn inline_changes(changes: &str, repair: Option<&str>) -> Option<String> {
    (changes.len() + repair.map_or(0, str::len) <= 64 * 1024)
        .then(|| json!({"changes":changes,"repair":repair}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inline_budget_never_truncates_a_change_or_splits_the_repair() {
        let patch = "é".repeat(32 * 1024);
        let changes: Value = serde_json::from_str(&inline_changes(&patch, None).unwrap()).unwrap();
        assert_eq!(changes["changes"], patch);
        assert!(inline_changes(&patch, Some("x")).is_none());
        assert!(inline_changes(&(patch + "x"), None).is_none());
    }

    #[test]
    fn only_a_complete_unambiguous_judgment_on_this_tree_can_approve() {
        let valid =
            json!({"verdict":"approved","tree":"abc","evidence":"calculator.py adds","gaps":""});
        assert_eq!(
            assess(&valid.to_string(), "abc", true).verdict,
            Verdict::Approved
        );
        for (key, value) in [
            ("verdict", "yes"),
            ("tree", "def"),
            ("gaps", "untested"),
            ("evidence", " "),
            ("extra", "ignored"),
        ] {
            let mut item = valid.clone();
            item[key] = json!(value);
            assert_eq!(
                assess(&item.to_string(), "abc", true).verdict,
                Verdict::Inconclusive
            );
        }
        for text in [
            "",
            "approved",
            "{}",
            "null",
            "[]",
            r#"["abc","approved","calculator.py adds",""]"#,
            r#"{"tree":"abc","verdict":"changes_requested","verdict":"approved","evidence":"calculator.py adds","gaps":""}"#,
        ] {
            assert_eq!(assess(text, "abc", true).verdict, Verdict::Inconclusive);
        }
    }
}
