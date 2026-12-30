//! DEV's own conversation across a repair. DEV fixes what REV or a check
//! found in the conversation that built it, while the same model works on;
//! a switch, a conversation that is gone and joined units start fresh from
//! the agreed requirements. REV and PLN always start fresh.
use super::*;

const GO_ON: &str = "\nContinue this conversation: you built this candidate here.\n";
const BROKE_OFF: &str = "\nAn earlier turn on this repair broke off. Its edits may be in this checkout: inspect it and go on.\n";

impl Sprint<'_> {
    /// The conversation DEV can go on in with this lead.
    pub(super) async fn dev_thread(&self, lead: &Lead) -> Result<Option<Uuid>> {
        // Each unit was built in a conversation of its own.
        if self.plan.joined() || self.plan.bot_pr.is_some() {
            return Ok(None);
        }
        let last = sqlx::query_as::<_, (Uuid, String, Option<String>, Option<String>)>(
            "SELECT s.session_id,s.provider,s.model,s.effort FROM runs s
             LEFT JOIN work_items w ON w.id=s.item_id
             WHERE s.parent_run=$1 AND s.step IN ('develop','unit','repair') AND s.session_id IS NOT NULL
               AND w.kind IS DISTINCT FROM 'report'
             ORDER BY s.created_at DESC,s.id DESC LIMIT 1",
        )
        .bind(self.id)
        .fetch_optional(&self.app.db)
        .await?;
        Ok(last
            .filter(|(_, provider, model, effort)| {
                (provider, model, effort) == (&lead.provider, &lead.model, &lead.effort)
            })
            .map(|(session, ..)| session))
    }

    /// The conversation the chat goes on in after approved work: DEV's, when
    /// it holds all of it. A unit or a repair that started fresh saw only
    /// what it was handed.
    pub(super) async fn dev_session(&self) -> Result<(Option<Uuid>, bool)> {
        if self.plan.multi() && !self.plan.whole_thread() {
            return Ok((None, false));
        }
        let steps = sqlx::query_as::<_, (Uuid, bool, bool)>(
            "SELECT session_id,native_compacted,step='repair' FROM runs WHERE parent_run=$1
               AND step IN ('develop','unit','repair') AND session_id IS NOT NULL
             ORDER BY created_at DESC,id DESC",
        )
        .bind(self.id)
        .fetch_all(&self.app.db)
        .await?;
        let built = steps.iter().find(|(.., repair)| !repair).map(|s| s.0);
        Ok(match (steps.first(), built) {
            (Some((_, compacted, _)), Some(built))
                if steps.iter().all(|(s, _, repair)| !repair || *s == built) =>
            {
                (Some(built), *compacted)
            }
            _ => (None, false),
        })
    }

    /// One repair turn, in DEV's conversation where `job` names it. When the
    /// harness cannot open that, once more in a fresh one.
    pub(super) async fn develop_on(
        &mut self,
        job: &mut Job,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Outcome> {
        if job.session.is_none() {
            return self.develop(job, stop).await;
        }
        let prompt = job.prompt.clone();
        job.prompt += GO_ON;
        match self.develop(job, stop).await {
            Err(error)
                if !error.is::<runner::limits::Limited>()
                    && !*stop.borrow()
                    && job.inbox.as_ref().is_none_or(|i| !i.said())
                    && current(self.app, self.id).await.is_ok() =>
            {
                eprintln!("DEV of {} starts a fresh conversation: {error:#}", self.id);
                job.prompt = prompt + BROKE_OFF + &self.decisions;
                job.session = None;
                self.develop(job, stop).await
            }
            result => result,
        }
    }
}
