-- Eligibility is derived when the server accepts a turn, not requested.
-- Keep earlier assignments and already scheduled follow-ups as they were.
ALTER TABLE runs RENAME COLUMN wake_on_jobs TO job_follow_up;
-- A final result delivered to the agent in the job's own turn. Operator
-- reads, list summaries and a look at a live job do not count.
ALTER TABLE background_jobs ADD COLUMN result_read boolean NOT NULL DEFAULT false;
