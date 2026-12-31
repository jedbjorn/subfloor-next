//! DEV's own conversation across a repair. DEV fixes what REV or a check
//! found in the conversation that built it, while the same model works on and
//! that conversation is small and still in the provider's cache; otherwise,
//! and for the first repair of joined units, it starts fresh from the agreed
//! requirements and a brief. REV and PLN always start fresh.
use super::*;

const GO_ON: &str = "\nContinue this conversation: you built this candidate here.\n";
const BROKE_OFF: &str = "\nAn earlier turn on this repair broke off. Its edits may be in this checkout: inspect it and go on.\n";

impl Sprint<'_> {
    /// The conversation DEV can go on in with this lead.
    pub(super) async fn dev_thread(&self, lead: &Lead) -> Result<Option<Uuid>> {
        if self.plan.bot_pr.is_some() {
            return Ok(None);
        }
        // Only a repair has seen all the independently built units together.
        let last = sqlx::query_as::<_, (Uuid, String, Option<String>, i64, Option<i64>)>(
            "SELECT s.session_id,s.provider,s.model,
                extract(epoch FROM now()-coalesce(s.finished_at,now()))::bigint,
                (s.context_stats->>'context_tokens')::bigint FROM runs s
             LEFT JOIN work_items w ON w.id=s.item_id
             WHERE s.parent_run=$1 AND s.step IN ('develop','unit','repair') AND s.session_id IS NOT NULL
               AND (NOT $2 OR s.step='repair')
               AND w.kind IS DISTINCT FROM 'report'
             ORDER BY s.created_at DESC,s.id DESC LIMIT 1",
        )
        .bind(self.id)
        .bind(self.plan.joined())
        .fetch_optional(&self.app.db)
        .await?;
        Ok(last
            .filter(|(_, provider, model, idle, tokens)| {
                provider == &lead.provider
                    && model == &lead.model
                    && crate::compaction::same_session(provider, *idle, *tokens)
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

    /// Retry an unopened repair once. Only a missing session warrants replay.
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
        let result = self.develop(job, stop).await;
        let Err(error) = &result else {
            return result;
        };
        if runner::limits::interruption(error).is_some()
            || error.is::<waiting::Parked>()
            || *stop.borrow()
            || job.inbox.as_ref().is_some_and(|i| i.said())
            || current(self.app, self.id).await.is_err()
        {
            return result;
        }
        // Only the harness's explicit loss notice, not a refusal to reopen.
        if crate::history::gone(error) {
            job.prompt = prompt + BROKE_OFF + &self.decisions;
            job.session = None;
        } else {
            // develop may have appended instructions. Restore the original.
            job.prompt = prompt + GO_ON;
        }
        self.develop(job, stop).await
    }
}
