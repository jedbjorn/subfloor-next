-- Processes end with the server; the work goes on (src/resume.rs). A turn, a
-- background job or research cut off by a restart, a sleep or a usage limit
-- keeps its row and continues from it.

-- When the server was last alive, and whether it stopped by itself. A crash
-- counts against the work that was running; a clean stop does not.
CREATE TABLE server_alive (
    one boolean PRIMARY KEY DEFAULT true CHECK (one),
    at timestamptz NOT NULL DEFAULT now(),
    clean boolean NOT NULL DEFAULT true
);
INSERT INTO server_alive DEFAULT VALUES;

-- Crashes in a row without progress. An attempt that lived half an hour made
-- some, so the count starts over.
CREATE FUNCTION next_crash(crashes integer, started timestamptz) RETURNS integer LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN clean THEN crashes
                WHEN at-started>=interval '30 minutes' THEN 1
                ELSE crashes+1 END FROM server_alive
$$;

ALTER TABLE runs
    ADD COLUMN crashes integer NOT NULL DEFAULT 0,
    -- Why the turn continues instead of starting. Null for one that never stopped.
    ADD COLUMN resume text CHECK (resume IN ('restart','sleep','limit','switch')),
    -- The model answered something, in this native session. Empty when the
    -- lead changed since.
    ADD COLUMN began boolean NOT NULL DEFAULT false,
    ADD COLUMN live_session uuid,
    -- Whose access that session was opened with.
    ADD COLUMN live_access text,
    -- A server or setup operation chosen but not yet recorded as done.
    ADD COLUMN in_flight text,
    -- Paused at a usage limit until then.
    ADD COLUMN resume_at timestamptz,
    ADD COLUMN limit_tries integer NOT NULL DEFAULT 0;
CREATE INDEX paused_runs ON runs(resume_at) WHERE resume_at IS NOT NULL;

ALTER TABLE background_jobs
    ADD COLUMN crashes integer NOT NULL DEFAULT 0,
    ADD COLUMN restarts integer NOT NULL DEFAULT 0;
ALTER TABLE research_runs
    ADD COLUMN crashes integer NOT NULL DEFAULT 0,
    ADD COLUMN restarts integer NOT NULL DEFAULT 0,
    ADD COLUMN wait_until timestamptz,
    ADD COLUMN limit_tries integer NOT NULL DEFAULT 0;
ALTER TABLE acceptance_checks ADD COLUMN crashes integer NOT NULL DEFAULT 0;

-- Work already waiting on a limit when this version starts.
UPDATE runs r SET resume_at=coalesce(to_timestamp((r.delivery#>>'{paused,reset_at}')::bigint),now()+interval '15 minutes')
WHERE r.status='blocked' AND NOT r.cancel_requested AND r.delivery->>'stage'='limited'
  AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=r.conversation_id
      AND (newer.created_at,newer.id)>(r.created_at,r.id));

-- What a person sent during a turn that continues, now or after a pause, is
-- still delivered. One whose delivery was cut off is sent again: the turn is
-- told to look at what is already done. Work that ends closes what is left.
CREATE OR REPLACE FUNCTION close_live_input() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status<>'blocked' OR NEW.cancel_requested THEN
        NEW.resume_at := NULL;
    END IF;
    IF NOT NEW.cancel_requested AND (NEW.resume_at IS NOT NULL OR (OLD.status='running' AND NEW.status='queued')) THEN
        NEW.input_open := false;
        IF NEW.delivery IS NOT NULL THEN
            NEW.live_message := '';
        END IF;
        UPDATE run_inputs SET status='pending' WHERE run_id=NEW.id AND status='sending';
    ELSIF OLD.input_open AND (NOT NEW.input_open OR NEW.status <> 'running' OR NEW.cancel_requested) THEN
        NEW.input_open := false;
        NEW.live_message := '';
        UPDATE run_inputs SET status=CASE WHEN status='pending' THEN 'missed' ELSE 'unconfirmed' END
            WHERE run_id=NEW.id AND status IN ('pending','sending');
    ELSIF NEW.status NOT IN ('queued','running') THEN
        UPDATE run_inputs SET status='missed' WHERE run_id=NEW.id AND status='pending';
    END IF;
    RETURN NEW;
END $$;

-- A person's next message, or a job follow-up, ends the wait of the single
-- turn paused in that chat. A turn a role's message woke does not.
CREATE FUNCTION end_wait() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE runs SET status=status,resume_at=NULL,progress='Stopped at a usage limit'
        WHERE resume_at IS NOT NULL AND delivery IS NULL AND conversation_id=NEW.conversation_id AND id<>NEW.id;
    RETURN NULL;
END $$;
CREATE TRIGGER new_turn AFTER INSERT ON runs FOR EACH ROW
    WHEN (NEW.parent_run IS NULL AND NEW.role_message IS NULL) EXECUTE FUNCTION end_wait();
