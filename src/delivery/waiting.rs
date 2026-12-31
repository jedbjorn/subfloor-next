//! A DEV step whose background jobs are still at work when its turn ends.
//! The step goes back in the queue without a seat or a model
//! (`scheduler::Wait::Jobs`) and goes on when its jobs have ended, or at once
//! when one fails or stands still. A session the provider still has in its
//! cache, and that is small, gets just the results. Otherwise a fresh one
//! starts from the step's own request with a brief.
use super::*;
use crate::{
    background::{News, Of},
    compaction::same_session,
};

/// The part of an earlier answer a prompt carries; the whole of it is a file.
const END: usize = 4096;

/// What a turn left on its step's row when it ended to wait.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Waited {
    session: Uuid,
    provider: String,
    model: Option<String>,
    /// The size of the session, where the harness reports it.
    tokens: Option<i64>,
    /// When the turn ended, in Unix seconds.
    ended: i64,
    base: String,
    tree: String,
    /// What DEV said in the turns of this step so far.
    said: String,
    turns: usize,
    /// The step's restarts until then.
    restarts: i32,
}

/// The step waits: its turn is over, its work is not.
#[derive(Debug)]
pub(crate) struct Parked;

impl std::fmt::Display for Parked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Waiting for background jobs")
    }
}

impl std::error::Error for Parked {}

const GO_ON: &str = "Go on with the same task: act on these results, then finish it.\n";

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Sprint<'_> {
    /// What this step's own row holds from the turn that ended to wait.
    pub(super) async fn load_wait(&mut self, step: &crate::conductor::Step) -> Result<()> {
        self.waited =
            sqlx::query_scalar::<_, Option<Json<Waited>>>("SELECT job_wait FROM runs WHERE id=$1")
                .bind(step.id)
                .fetch_one(&self.app.db)
                .await?
                .map(|waited| waited.0);
        self.broke_off = step.restarts > self.waited.as_ref().map_or(0, |w| w.restarts);
        self.restarts = step.restarts;
        // Its edits are on disk, as after a restart.
        self.restarted = step.restarts > 0 || self.waited.is_some();
        Ok(())
    }

    /// The session of the turn that ended to wait, if it is still worth
    /// going on in.
    pub(super) fn own_session(&self, lead: &Lead) -> Option<Uuid> {
        self.waited
            .as_ref()
            .filter(|w| {
                w.provider == lead.provider
                    && w.model == lead.model
                    && same_session(&w.provider, now() - w.ended, w.tokens)
            })
            .map(|w| w.session)
    }

    /// What a fresh session needs to know of work it did not see: the files
    /// that changed and what DEV said about them.
    pub(super) async fn handover(
        &self,
        job: &Job,
        base: &str,
        tree: &str,
        said: &str,
    ) -> Result<String> {
        let said = match &job.full {
            Some(files) => files.short(&files.name("earlier-answer.md"), said, END),
            None => crate::full::lean(None, json!(said))
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        };
        Ok(format!(
            "\nThe work so far is in this checkout. Changed files:\n{}\nWhat DEV said about it:\n{said}\n",
            runner::changed_files(job, base, tree).await?
        ))
    }

    /// Start an editing turn: with what is new about this work's jobs, and
    /// after a wait in the right session.
    pub(super) async fn open(
        &mut self,
        job: &mut Job,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Outcome> {
        let news = if job.background.is_some() {
            News::load(self.app, Of::Work(self.id)).await?
        } else {
            News::default()
        };
        let mut done = None;
        if let Some(waited) = &self.waited {
            let brief = format!(
                "\nAn earlier turn on this step started background jobs and ended. You go on in a new conversation.\n{}{}{GO_ON}",
                self.handover(job, &waited.base, &waited.tree, &waited.said)
                    .await?,
                news.text(false)
            );
            let fresh = std::mem::take(&mut job.prompt) + &brief;
            if job.session.is_some() {
                job.prompt = format!("{}{GO_ON}{}", news.text(false), self.restart_note());
                let pictures = std::mem::take(&mut job.pictures);
                match self.launch(job, stop).await {
                    Err(error) if crate::history::gone(&error) => {
                        job.session = None;
                        job.pictures = pictures;
                    }
                    ended => done = Some(ended?),
                }
            }
            if done.is_none() {
                job.prompt = fresh;
            }
        } else if news.any() {
            job.prompt += &news.text(false);
        }
        let done = match (done, self.chat.take().filter(|_| job.session.is_some())) {
            (Some(done), _) => done,
            (None, Some(chat)) => {
                Box::pin(chat.start(self.app, job, Some(&self.plan), stop)).await?
            }
            (None, None) => self.launch(job, stop).await?,
        };
        // A restart before this tells it again.
        news.told(&mut *self.app.db.acquire().await?).await?;
        Ok(done)
    }

    async fn launch(&self, job: &Job, stop: &mut watch::Receiver<bool>) -> Result<Outcome> {
        jobs::dispatch(self.app, self.id, self.login, job, Phase::Develop, stop).await
    }

    /// End the turn here when its jobs have something to say yet. The step
    /// then waits in the queue, and `Parked` winds its turn down.
    pub(super) async fn wait_for_jobs(&mut self, job: &Job, done: &Outcome) -> Result<()> {
        let (Some(step), Some(session)) = (self.step, done.session) else {
            return Ok(());
        };
        if job.background.is_none() || done.question.is_some() {
            return Ok(());
        }
        // One the agent stopped itself is no reason to wait.
        let due = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM background_jobs WHERE source_run=$1 AND NOT result_read)",
        )
        .bind(self.id)
        .fetch_one(&self.app.db)
        .await?;
        if !due {
            return Ok(());
        }
        let before = self.waited.as_ref();
        let turns = before.map_or(0, |w| w.turns) + 1;
        let waited = Waited {
            session,
            provider: job.provider.clone(),
            model: job.model.clone(),
            tokens: done.telemetry.context.context,
            ended: now(),
            base: done.base.clone(),
            tree: done.tree.clone(),
            said: self.so_far(&done.answer).replace('\0', ""),
            turns,
            restarts: self.restarts,
        };
        self.record_wait(job, done, step, turns).await?;
        self.readings_saved &= done.readings_saved;
        self.plan.readings_lost |= !done.readings_saved;
        let stage = self.plan.stage.clone();
        self.save(&stage, "DEV is waiting for its background jobs", None)
            .await?;
        self.step_session(session, done.compacted, waited.tokens)
            .await?;
        let parked = sqlx::query(
            "UPDATE runs SET status='queued',job_wake='pending',job_wait=$2,opening=false,held=NULL,
                progress='Waiting for background jobs'
             WHERE id=$1 AND status='running' AND NOT cancel_requested",
        )
        .bind(step)
        .bind(Json(&waited))
        .execute(&self.app.db)
        .await?
        .rows_affected();
        if parked == 1 {
            return Err(Parked.into());
        }
        Ok(())
    }

    /// The turn's own usage row; the lead's stays one row a run.
    async fn record_wait(&self, job: &Job, done: &Outcome, step: Uuid, turns: usize) -> Result<()> {
        let at = self.at.as_ref().context("Missing the step that waits.")?;
        let name = match (at.step.as_str(), at.unit) {
            ("develop", _) => {
                models::record_more(self.app, self.id, &done.telemetry).await?;
                return Ok(());
            }
            (_, Some(unit)) => format!("unit{unit}"),
            _ if at.round == 0 => "repair".into(),
            _ => "repair2".into(),
        };
        let route =
            json!({"provider":job.provider,"model":job.model,"effort":job.effort,"reason":null});
        let part = format!("{step}/job{turns}");
        models::record(
            self.app,
            self.id,
            &done.telemetry,
            &name,
            &part,
            Some(route),
        )
        .await?;
        Ok(())
    }

    /// The answer of this turn after those of the step's earlier ones.
    pub(super) fn so_far(&self, answer: &str) -> String {
        match &self.waited {
            Some(waited) => format!("{}\n\n{answer}", waited.said),
            None => answer.to_owned(),
        }
    }
}
