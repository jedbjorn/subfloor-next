//! DEV's own conversation across a repair. DEV fixes what REV or a check
//! found in the conversation that built it, while the same model works on and
//! that conversation is small and still in the provider's cache; otherwise,
//! and for the first repair of joined units, it starts fresh from the agreed
//! requirements and a brief. REV and PLN always start fresh.
//!
//! That conversation holds the role, the rules, the spec and what DEV said:
//! a repair in it brings only what is new. One that was compacted gets the
//! whole text again.
use super::*;

const GO_ON: &str = "\nContinue this conversation: you built this candidate here.\n";
const BROKE_OFF: &str = "\nAn earlier turn on this repair broke off. Its edits may be in this checkout: inspect it and go on.\n";

impl Sprint<'_> {
    /// The conversation DEV can go on in with this lead, and since when it has
    /// what it was told. None there: it was compacted.
    pub(super) async fn dev_thread(&self, lead: &Lead) -> Result<Option<(Uuid, Option<String>)>> {
        if self.plan.bot_pr.is_some() {
            return Ok(None);
        }
        // Only a repair has seen all the independently built units together.
        let last = sqlx::query_as::<_, (Uuid, String, Option<String>, i64, Option<i64>, Option<String>)>(
            "SELECT s.session_id,s.provider,s.model,
                extract(epoch FROM now()-coalesce(s.finished_at,now()))::bigint,
                (s.context_stats->>'context_tokens')::bigint,
                CASE WHEN NOT s.native_compacted THEN s.started_at::text END FROM runs s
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
            .filter(|(_, provider, model, idle, tokens, _)| {
                provider == &lead.provider
                    && model == &lead.model
                    && crate::compaction::same_session(provider, *idle, *tokens)
            })
            .map(|(session, .., since)| (session, since)))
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

    /// What a repair says in the conversation that has the rest: what the
    /// person or PLN said since its last turn, and how the candidate fared.
    pub(super) async fn since(&self, job: &Job, attempt: usize, since: &str) -> Result<String> {
        let updates = self.updates(Some(since)).await?;
        let updates: Vec<_> = updates.into_iter().map(|(body, _)| body).collect();
        let mut news = String::new();
        if !updates.is_empty() {
            news += &format!(
                "Accepted updates from the person, in order: {}\n",
                json!(updates)
            );
        }
        if let Some(corrections) = self.corrections().await? {
            news += &format!("Spec corrections: {corrections}\n");
        }
        if self.plan.respecs.last().is_some_and(|r| r.round > attempt) {
            let spec = json!({"spec":self.plan.spec()});
            let spec = crate::full::lean(job.full.as_ref(), spec);
            news += &format!("The spec as corrected: {}\n", spec["spec"]);
        }
        let round = &self.plan.rounds[attempt];
        news += &if round.check == "passed" && round.drive.is_none() {
            "The host's saved check passed.\n".to_owned()
        } else {
            format!("Host dev evidence: {}\n", self.evidence(job, round))
        };
        Ok(news)
    }

    /// Go on in that conversation. `whole`: the text for a new one, which
    /// only the harness's word that this one is gone calls for.
    pub(super) async fn develop_on(
        &mut self,
        job: &mut Job,
        whole: Option<String>,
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
            self.told = false;
            job.prompt = whole.unwrap_or(prompt) + BROKE_OFF;
            job.session = None;
        } else {
            // develop may have appended instructions. Restore the original.
            job.prompt = prompt + GO_ON;
        }
        self.develop(job, stop).await
    }
}
