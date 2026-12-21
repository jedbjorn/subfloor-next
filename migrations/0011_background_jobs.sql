-- An operator can authorize one continuation for the current assignment.
-- All of its jobs settle before that turn can be queued. Continuations
-- cannot implicitly authorize another continuation.
ALTER TABLE runs
    ADD COLUMN wake_on_jobs boolean NOT NULL DEFAULT false,
    ADD COLUMN job_wake text NOT NULL DEFAULT 'off'
        CHECK (job_wake IN ('off','pending','queued','skipped')),
    ADD COLUMN job_parent uuid UNIQUE REFERENCES runs,
    ADD CONSTRAINT no_automatic_wake_loop CHECK (job_parent IS NULL OR NOT wake_on_jobs);
CREATE INDEX waiting_for_jobs ON runs(created_at) WHERE job_wake = 'pending';

CREATE TABLE background_jobs (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    project_id uuid NOT NULL REFERENCES projects,
    owner_login text NOT NULL REFERENCES operators,
    source_run uuid REFERENCES runs,
    request_key uuid NOT NULL,
    label text NOT NULL,
    tree text NOT NULL,
    timeout_seconds integer NOT NULL CHECK (timeout_seconds BETWEEN 1 AND 86400),
    -- Only a queued command needs the arguments. Delete arguments on claim.
    argv text[],
    state text NOT NULL DEFAULT 'queued'
        CHECK (state IN ('queued','running','succeeded','failed','timed_out','cancelled','lost')),
    exit_code integer,
    started_at timestamptz,
    finished_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    cancel_requested boolean NOT NULL DEFAULT false,
    log text DEFAULT '',
    UNIQUE (owner_login,project_id,request_key)
);
CREATE INDEX job_queue ON background_jobs(id) WHERE state='queued';
CREATE INDEX job_history ON background_jobs(project_id,owner_login,id DESC);
CREATE INDEX job_source ON background_jobs(source_run);
CREATE INDEX job_retention ON background_jobs(finished_at) WHERE log IS NOT NULL;
