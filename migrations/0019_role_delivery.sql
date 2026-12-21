ALTER TABLE runs DROP CONSTRAINT reviewed_sprints;
ALTER TABLE runs ADD CONSTRAINT reviewed_delivery CHECK (delivery IS NULL OR
    (kind IN ('sprint','build') AND NOT wake_on_jobs AND job_parent IS NULL AND verify<>''
        AND (kind='sprint' OR delivery->>'planner' IS NULL)));

-- The stage can reopen, but a delayed message for the first repair must
-- never silently reach a second, separately authorized repair.
ALTER TABLE run_inputs ADD COLUMN round int CHECK (round BETWEEN 1 AND 3);
ALTER TABLE model_usage DROP CONSTRAINT model_usage_step_check;
ALTER TABLE model_usage ADD CONSTRAINT model_usage_step_check CHECK (
    step IN ('plan','lead','review','repair','recheck','repair2','recheck2','conclusion')
);
