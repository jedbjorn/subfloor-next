-- A reviewed candidate occupies one queue slot through both bounded rounds.
-- No continuation or extra provider use is implied for existing requests.
ALTER TABLE runs ADD COLUMN delivery jsonb,
    ADD CONSTRAINT reviewed_sprints CHECK (
        delivery IS NULL OR (kind='sprint' AND NOT wake_on_jobs AND job_parent IS NULL AND verify<>'')
    );

-- Preserve attribution of each native turn, even when reserve routing switches
-- provider between review, repair and re-review.
ALTER TABLE model_usage
    DROP CONSTRAINT model_usage_pkey,
    ADD COLUMN step text NOT NULL DEFAULT 'lead'
        CHECK (step IN ('lead','review','repair','recheck')),
    ADD COLUMN route jsonb,
    ADD PRIMARY KEY (run_id,step);

-- Both DEV phases share the same run and idempotency keys. Preserve the
-- recipient even if a different provider is used for the authorized repair.
ALTER TABLE run_inputs ADD COLUMN stage text CHECK (stage IN ('development','repair'));
