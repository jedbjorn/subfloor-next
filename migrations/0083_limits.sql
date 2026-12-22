-- The limits the operator reviewed on 22 December 2026.

-- Role messages up to 16 KiB (src/messages.rs).
ALTER TABLE role_messages DROP CONSTRAINT role_messages_body_check,
    ADD CONSTRAINT role_messages_body_check CHECK (octet_length(body) BETWEEN 1 AND 16384);

-- PLN reviews a stream of any size for a split (src/planning/splits.rs).
CREATE OR REPLACE FUNCTION stream_split_snapshot(project uuid, stream uuid) RETURNS jsonb
LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object('name',s.name,'purpose',s.purpose,'features',ARRAY(
        SELECT jsonb_build_object('id',id,'revision',revision,'title',title,
                                  'summary',left(summary,180))
        FROM features WHERE project_id=project AND stream_id=stream ORDER BY id
    ))
    FROM streams s WHERE s.project_id=project AND s.id=stream
      AND NOT EXISTS(SELECT FROM streams WHERE project_id=project AND parent_id=stream)
$$;

-- Turns at once follow the host; the owner can choose up to 32
-- (src/scheduler.rs).
ALTER TABLE scheduler_settings DROP CONSTRAINT scheduler_settings_max_turns_check,
    ADD CONSTRAINT scheduler_settings_max_turns_check CHECK (max_turns BETWEEN 1 AND 32);

-- Reviewed work of any size: the linked specs and decisions its prompts name
-- but do not show, as they were at launch. The read-only roles get each one
-- as a file (src/planning/scope.rs).
CREATE TABLE run_scope (
    run_id uuid NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    file text NOT NULL,
    body text NOT NULL,
    PRIMARY KEY (run_id,file)
);

-- Mixed helpers are counted by nothing but their tokens (src/helpers.rs).
ALTER TABLE runs DROP CONSTRAINT runs_check1,
    ADD CONSTRAINT runs_check1 CHECK (
        mixed_helpers IS NULL OR (
            kind='build' AND provider='codex' AND lead_policy IS NULL
            AND NOT wake_on_jobs AND job_parent IS NULL
            AND jsonb_array_length(mixed_helpers->'choices') BETWEEN 1 AND 3
        )
    );

-- Up to 12 checks after Verification (src/runner/checks.rs).
ALTER TABLE project_environments DROP CONSTRAINT project_environments_check1,
    ADD CONSTRAINT project_environments_named_checks CHECK (
        jsonb_array_length(named_checks) <= 12 AND (named_checks='[]' OR verify<>''));

-- A test box can be held for a day (src/environments/boxes/rules.rs).
ALTER TABLE box_queue DROP CONSTRAINT box_queue_minutes_check,
    ADD CONSTRAINT box_queue_minutes_check CHECK (minutes BETWEEN 5 AND 1440);

-- Event-driven fixes run one at a time per project, on any number of days.
ALTER TABLE maintenance_events DROP CONSTRAINT maintenance_events_project_id_started_on_key;

-- Limits the server owner sets (src/limits.rs): published files in GB, those
-- kept past their expiry, and the share of a plan's usage that holds work.
CREATE TABLE server_limits (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    files_gb integer NOT NULL DEFAULT 10 CHECK (files_gb BETWEEN 1 AND 1000),
    kept_gb integer NOT NULL DEFAULT 5 CHECK (kept_gb BETWEEN 1 AND files_gb),
    reserve integer NOT NULL DEFAULT 90 CHECK (reserve BETWEEN 50 AND 100 AND reserve % 5 = 0)
);
INSERT INTO server_limits DEFAULT VALUES;

-- A Live drive proof can be kept like any other file.
ALTER TABLE outputs DROP CONSTRAINT outputs_check,
    ADD CONSTRAINT outputs_kept CHECK (kept_at IS NULL OR bytes IS NOT NULL);
CREATE OR REPLACE FUNCTION output_info(id uuid, name text, kind text, expires_at timestamptz,
    kept_at timestamptz, drive_round integer, size integer, finished boolean)
RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'id',id, 'name',name, 'kind',kind, 'url','/api/outputs/'||id,
        'expires_at',expires_at, 'kept_at',kept_at, 'drive_round',drive_round,
        'deadline_passed',expires_at<=statement_timestamp(), 'expired',NOT live,
        'size',CASE WHEN live THEN size ELSE 0 END,
        'can_keep',live AND finished)
    FROM (SELECT size IS NOT NULL AND
        (kept_at IS NOT NULL OR expires_at>statement_timestamp()) AS live) availability
$$;

-- Work held at the usage reserve, and a person's approval to go over it.
ALTER TABLE runs ADD COLUMN reserve_held boolean NOT NULL DEFAULT false,
    ADD COLUMN over_reserve boolean NOT NULL DEFAULT false;

-- How far one research run may go (src/research.rs).
ALTER TABLE research_runs ADD COLUMN size jsonb;

-- A question waits ten minutes now: the run's clock pauses for all of it.
CREATE OR REPLACE FUNCTION operator_waits(assignment uuid, thread uuid) RETURNS jsonb
LANGUAGE sql STABLE STRICT AS $$
    SELECT jsonb_agg(jsonb_build_array(
        run_ms(q.created_at),
        run_ms(least(q.submitted_at, q.closed_at, q.expires_at, statement_timestamp())),
        CASE WHEN q.status='pending' AND q.expires_at>statement_timestamp()
            THEN run_ms(q.expires_at) END
    ) ORDER BY q.created_at)
    FROM run_questions q
    WHERE q.run_id=assignment AND q.conversation_id=thread
      AND q.created_at BETWEEN 'epoch' AND statement_timestamp()
      AND q.expires_at<=q.created_at+interval '11 minutes'
      AND CASE q.status
          WHEN 'pending' THEN q.submitted_at IS NULL AND EXISTS (SELECT FROM active_questions a WHERE a.id=q.id)
          WHEN 'expired' THEN q.submitted_at IS NULL
          WHEN 'interrupted' THEN true
          ELSE q.submitted_at IS NOT NULL END
$$;
