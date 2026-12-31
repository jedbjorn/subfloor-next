//! What DEV marks with `sc work` beside its message. All of it is optional:
//! the work itself is in the checkout.
use super::*;
use crate::marks::{Args, Grant, Mark};

#[derive(Serialize, Deserialize, Default)]
pub(super) struct Work {
    tested: Vec<Tested>,
    added: Vec<Added>,
    /// Why a private detail has to stay, for the person who decides.
    pub(super) keeps: Option<String>,
    /// What only the person can enter. The work stops for it.
    stop: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Tested {
    name: String,
    /// What went wrong. None: it passed.
    failed: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub(super) struct Added {
    pub(super) path: String,
    pub(super) why: String,
}

impl Mark for Work {
    const WORD: &'static str = "work";
    const HELP: &'static str = r#"sc work tested "NAME"        a test you ran that passed
sc work tested "NAME" --failed "WHAT HAPPENED"
sc work added PATH "WHY"     something new, and why existing code could not be changed instead
sc work keep "WHY"           why a private detail has to stay where it is
sc work stop "WHAT"          the work needs a sign-in, key or credential only the person can enter: it stops and asks for it
sc work clear                forget what was marked here"#;
    const BESIDE: bool = true;

    fn take(&mut self, args: &mut Args) -> Result<String, String> {
        match args.text("what to mark")?.as_str() {
            "tested" => {
                let failed = args.option("failed")?;
                let name = args.title("the test’s name")?;
                self.tested.retain(|t| t.name != name);
                self.tested.push(Tested { name, failed });
                Ok("Saved for REV.".into())
            }
            "added" => {
                let path = args.title("its path")?;
                let why = args.text("why existing code could not be changed instead")?;
                self.added.retain(|a| a.path != path);
                self.added.push(Added { path, why });
                Ok("Saved for REV.".into())
            }
            "keep" => {
                self.keeps = Some(args.text("why it has to stay")?);
                Ok("Saved for the person who decides.".into())
            }
            "stop" => {
                let what = args.text("what the person has to enter")?;
                crate::receipt::fits(&what, crate::checkin::LINE, "it")?;
                self.stop = Some(crate::checkin::line(&what).ok_or("Say it in one line.")?);
                Ok("Saved. Finish what does not need it, then end your turn: the work stops there and asks the person.".into())
            }
            "clear" => {
                *self = Self::default();
                Ok("Cleared.".into())
            }
            other => Err(format!("sc work has no “{other}”.")),
        }
    }

    fn stops(&self) -> Option<String> {
        self.stop.clone()
    }

    fn given(&self) -> String {
        let tested = self.tested.iter().map(|t| format!("tested {}", t.name));
        let added = self.added.iter().map(|a| format!("added {}", a.path));
        let keep = self.keeps.iter().map(|why| format!("keep {why}"));
        let stop = self.stop.iter().map(|what| format!("stop {what}"));
        let all: Vec<_> = tested.chain(added).chain(keep).chain(stop).collect();
        all.join("; ")
    }
}

/// How DEV hands over: on every turn of reviewed work.
pub(super) const TESTED: &str = "Mark each test you ran with sc work tested \"NAME\", or with --failed \"WHAT HAPPENED\": REV relies on it instead of running it again.\n";
pub(super) const ADDED: &str = "\nMark each new service, module, screen element, animation, table, route, setting or dependency of this turn with sc work added PATH \"WHAT IT IS AND WHY EXISTING CODE COULD NOT BE CHANGED INSTEAD\". Keep it public.\n";

impl Sprint<'_> {
    /// What a DEV turn can mark. A Dependabot repair has nothing to: it runs
    /// no tests and adds nothing.
    pub(super) async fn work_marks(&self, job: &mut Job) -> Result<()> {
        if let Some(step) = self.step.filter(|_| self.plan.bot_pr.is_none()) {
            let grant = Grant::new(self.app, step);
            grant.take_over::<Work>("").await?;
            let grant = grant.may(Work::default(), "").await?;
            let grant = grant.may(yolo::Took::default(), "").await?;
            // Of a turn of this step that was cut off.
            job.prompt += &grant.so_far().await?;
            job.marks = Some(grant.saves(self.id, "DEV"));
        }
        Ok(())
    }

    /// The step's turns ended: what they marked is used now.
    pub(super) async fn work_ended(&self, job: &Job) -> Result<()> {
        if let Some(marks) = &job.marks {
            self.keep_liberties(marks).await?;
            marks.end("").await?;
        }
        Ok(())
    }

    /// What DEV marked in this work, the units on its branch included. A
    /// later word on the same test or path counts. `repair`: of the repair
    /// after that round only.
    async fn worked(&self, repair: Option<usize>) -> Result<Vec<Work>> {
        let rows = sqlx::query_scalar::<_, Json<Work>>(
            "SELECT s.marks#>'{work,mark}' FROM runs s
             WHERE s.marks ? 'work' AND CASE WHEN $2::int IS NULL
                 THEN s.parent_run IN (SELECT $1 UNION ALL
                    SELECT unit_run FROM work_items WHERE run_id=$1 AND landed IS NOT NULL)
                 ELSE s.parent_run=$1 AND s.step='repair' AND s.step_round=$2 END
             ORDER BY s.created_at,s.id",
        )
        .bind(self.id)
        .bind(repair.map(|n| n as i32))
        .fetch_all(&self.app.db)
        .await?;
        Ok(rows.into_iter().map(|row| row.0).collect())
    }

    /// The tests DEV says it ran. The rest of its account stays out of a
    /// review: it is no evidence for its own approval.
    pub(super) async fn tested(&self) -> Result<Vec<String>> {
        let mut tests: Vec<Tested> = Vec::new();
        for test in self.worked(None).await?.into_iter().flat_map(|w| w.tested) {
            tests.retain(|t| t.name != test.name);
            tests.push(test);
        }
        let line = |t: Tested| match t.failed {
            Some(why) => format!("{} — failed: {why}", t.name),
            None => format!("{} — passed", t.name),
        };
        Ok(tests.into_iter().map(line).collect())
    }

    pub(super) async fn added(&self, repair: Option<usize>) -> Result<Vec<Added>> {
        let mut all: Vec<Added> = Vec::new();
        for item in self.worked(repair).await?.into_iter().flat_map(|w| w.added) {
            all.retain(|a| a.path != item.path);
            all.push(item);
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_word_on_a_test_counts_and_a_stop_is_one_line() {
        let mut work = Work::default();
        let mut mark =
            |words: &[&str]| work.take(&mut Args::new(words.iter().map(|w| w.to_string())));
        mark(&["tested", "sums", "--failed", "2+2 gave 5"]).unwrap();
        mark(&["tested", "sums"]).unwrap();
        assert!(mark(&["added", "new.py"]).is_err());
        assert!(mark(&["stop", "one\ntwo"]).is_err());
        mark(&["stop", "Enter the sandbox key in the vault"]).unwrap();
        assert!(work.tested.len() == 1 && work.tested[0].failed.is_none());
        assert_eq!(
            work.stops().as_deref(),
            Some("Enter the sandbox key in the vault")
        );
    }
}
