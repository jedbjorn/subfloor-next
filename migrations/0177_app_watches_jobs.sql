-- The app watches background jobs and brings the agent what they found
-- (Decision #159). A step of reviewed work can end its turn while a job
-- runs: its row goes back in the queue with `job_wake` pending and holds no
-- seat until there is something to tell. The scheduler sets it to queued
-- when the step goes on.
ALTER TABLE background_jobs
    -- What a running job shows: nothing new and no processor use for a
    -- while, or a part of it that failed already. Nothing is stopped for it.
    ADD COLUMN trouble text CHECK (trouble IN ('stalled','failing')),
    ADD COLUMN trouble_read boolean NOT NULL DEFAULT false;
-- `result_read` is in use again: results of work before this version are old.
UPDATE background_jobs SET result_read=true WHERE state NOT IN ('queued','running');

-- What a step left behind when it ended its turn to wait: its session, that
-- session's size, the checkout and its words so far (src/delivery/waiting.rs).
ALTER TABLE runs ADD COLUMN job_wait jsonb;

-- Whether waiting for these jobs still makes sense: one is at work and none
-- has a failure or a stall its agent does not know of.
CREATE FUNCTION jobs_hold(work uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM background_jobs WHERE source_run=work AND state IN ('queued','running'))
        AND NOT EXISTS(SELECT FROM background_jobs WHERE source_run=work AND (
            (state IN ('failed','timed_out','lost') AND NOT result_read)
            OR (state='running' AND trouble IS NOT NULL AND NOT trouble_read)))
$$;

-- As in 0096. A step cancelled while it waited for its jobs waits no more:
-- a pending wake would keep its chat open for good.
CREATE OR REPLACE FUNCTION cancel_steps() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE runs SET cancel_requested=true,
        status=CASE status WHEN 'running' THEN 'running' ELSE 'cancelled' END,
        progress=CASE status WHEN 'running' THEN 'Stopping…' ELSE 'Cancelled' END,
        question=CASE status WHEN 'blocked' THEN NULL ELSE question END,
        finished_at=CASE status WHEN 'running' THEN finished_at ELSE now() END
    WHERE sprint_run=NEW.id AND status IN ('queued','running','blocked') AND NOT cancel_requested;
    UPDATE runs SET cancel_requested=true,
        status=CASE status WHEN 'queued' THEN 'cancelled' ELSE status END,
        progress=CASE status WHEN 'queued' THEN 'Cancelled' ELSE 'Stopping…' END,
        finished_at=CASE status WHEN 'queued' THEN now() ELSE finished_at END,
        job_wake=CASE status WHEN 'queued' THEN 'off' ELSE job_wake END
    WHERE parent_run=NEW.id AND status IN ('queued','running') AND NOT cancel_requested;
    RETURN NULL;
END $$;
