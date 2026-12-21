-- One queue slot per host installation. Keep receipts across restarts without
-- retaining executable paths, CLI output, login details or project data.
CREATE TABLE harness_updates (
    provider text PRIMARY KEY CHECK (provider IN ('codex','claude')),
    revision uuid NOT NULL DEFAULT gen_random_uuid(),
    last_revision text,
    last_action text,
    state text NOT NULL DEFAULT 'idle' CHECK (state IN
        ('idle','requested','running','checked','changed','unchanged','cancelled','failed','unknown')),
    action text CHECK (action IN ('check','update')),
    automatic boolean NOT NULL DEFAULT false,
    target text,
    verified text,
    blocked boolean NOT NULL DEFAULT false,
    previous text,
    version text,
    detail text,
    at timestamptz
);
INSERT INTO harness_updates(provider) VALUES ('codex'),('claude');

CREATE INDEX harness_work_pending ON runs(id)
    WHERE status IN ('queued','running') OR job_wake='pending' OR input_open;

CREATE VIEW harness_work AS
    SELECT EXISTS(SELECT FROM runs WHERE status IN ('queued','running') OR job_wake='pending' OR input_open)
        OR EXISTS(SELECT FROM background_jobs WHERE state IN ('queued','running')) AS busy,
        (SELECT paused FROM machine_maintenance WHERE machine_id='00000000-0000-0000-0000-000000000001') AS paused;
