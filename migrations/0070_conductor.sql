-- A reviewed Build or a sprint is a sequence of durable steps (src/conductor).
-- The launch run is the envelope the operator sees: its record, steering,
-- questions, usage and timeline. Each model turn or host check of it is a
-- child run, the step, with its own status, seat, model and route reason.
-- A step survives a server restart: it goes back in the queue and resumes.
ALTER TABLE runs DROP CONSTRAINT runs_kind_check;
ALTER TABLE runs ADD CONSTRAINT runs_kind_check CHECK (kind IN ('ask','build','sprint','step'));

CREATE TABLE work_items (
    id bigserial PRIMARY KEY,
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    -- PLN's 1-based position, the unit's id in the plan.
    unit integer NOT NULL CHECK (unit BETWEEN 1 AND 10),
    position integer NOT NULL CHECK (position BETWEEN 1 AND 10),
    title text NOT NULL,
    task text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('build','report')),
    requires integer[] NOT NULL DEFAULT '{}',
    state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','active','done','stopped')),
    -- The review round the item's work is in. Units of one sprint are reviewed
    -- together, so they share the sprint's round.
    round integer NOT NULL DEFAULT 0 CHECK (round >= 0),
    conversation_id uuid NOT NULL REFERENCES conversations,
    worktree text NOT NULL DEFAULT '',
    base text,
    before_tree text,
    after_tree text,
    -- The tree REV approved with this item in it.
    approved_tree text,
    summary text,
    developer jsonb,
    route_reason text,
    -- The DEV session this item ended with, and whether it resumed the
    -- previous one or started from a fresh handoff.
    session_id uuid,
    resumed boolean NOT NULL DEFAULT false,
    fresh boolean NOT NULL DEFAULT false,
    started_ms bigint,
    ended_ms bigint,
    UNIQUE (run_id, unit)
);

ALTER TABLE runs ADD COLUMN parent_run uuid REFERENCES runs ON DELETE CASCADE,
    ADD COLUMN step text CHECK (step IN ('plan','assess','develop','unit','check','review','repair','conclude','settle')),
    ADD COLUMN step_round integer CHECK (step_round >= 0),
    ADD COLUMN item_id bigint REFERENCES work_items ON DELETE CASCADE,
    -- The seat a step takes: PLN, DEV or REV; none for a host-only step.
    ADD COLUMN seat text CHECK (seat IN ('PLN','DEV','REV')),
    -- Times the server restarted during this step.
    ADD COLUMN restarts integer NOT NULL DEFAULT 0 CHECK (restarts >= 0),
    -- The first step after the envelope started or resumed checks the dev target.
    ADD COLUMN opening boolean NOT NULL DEFAULT false,
    ADD COLUMN conducted boolean GENERATED ALWAYS AS (delivery IS NOT NULL AND parent_run IS NULL) STORED,
    ADD CONSTRAINT runs_step_shape CHECK ((parent_run IS NULL) = (step IS NULL) AND (kind='step') = (parent_run IS NOT NULL)
        AND (conversation_id IS NULL) = (parent_run IS NOT NULL));
-- A step belongs to its envelope, not to the chat: it is no turn of the
-- conversation, so chat pages, previews and "latest turn" checks never see it.
-- Its chat, project and worktree are its envelope's.
ALTER TABLE runs ALTER COLUMN conversation_id DROP NOT NULL;
CREATE INDEX runs_parent ON runs(parent_run, created_at) WHERE parent_run IS NOT NULL;

-- Units still run one at a time: one active step per envelope.
-- Parallel units (a later slice) replace this with one per work item.
CREATE UNIQUE INDEX one_active_step ON runs (parent_run)
    WHERE status IN ('queued','running') AND parent_run IS NOT NULL;

-- seat_work begin
-- A running turn holds the seat it took at admission. A step of reviewed
-- work holds a seat of its own role: DEV for development and repair, REV
-- for review, PLN for planning and the conclusion. Envelopes hold none.
CREATE OR REPLACE VIEW seat_work AS
    SELECT c.project_id,coalesce(r.seat,c.role) AS role,r.lane,r.id AS run_id,c.id AS conversation_id
    FROM runs r JOIN runs e ON e.id=coalesce(r.parent_run,r.id) JOIN conversations c ON c.id=e.conversation_id
    WHERE r.status='running' AND r.lane IS NOT NULL;
-- seat_work end

-- Units keep their rows: a unit left active when its envelope ends stops,
-- as the copy in the envelope's record does (stop_delivery_unit).
CREATE FUNCTION stop_work_items() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE work_items SET state='stopped',
        ended_ms=CASE WHEN NOT NEW.interrupted THEN run_ms(coalesce(NEW.finished_at,clock_timestamp())) END
    WHERE run_id=NEW.id AND state='active';
    RETURN NULL;
END $$;
CREATE TRIGGER stop_work_items AFTER UPDATE OF status ON runs
    FOR EACH ROW WHEN (NEW.delivery IS NOT NULL AND NEW.parent_run IS NULL AND OLD.status IN ('queued','running')
        AND NEW.status IN ('cancelled','failed','complete','verified'))
    EXECUTE FUNCTION stop_work_items();

-- Cancelling the envelope cancels its steps: a queued step ends at once, a
-- running one is asked to stop, and an envelope with nothing running ends.
CREATE FUNCTION cancel_envelope() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status='running' AND NOT EXISTS (
        SELECT FROM runs s WHERE s.parent_run=NEW.id AND s.status='running') THEN
        NEW.status := 'cancelled';
        NEW.progress := 'Cancelled';
        NEW.finished_at := coalesce(NEW.finished_at,now());
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER cancel_envelope BEFORE UPDATE OF cancel_requested ON runs
    FOR EACH ROW WHEN (NEW.cancel_requested AND NOT OLD.cancel_requested
        AND NEW.delivery IS NOT NULL AND NEW.parent_run IS NULL)
    EXECUTE FUNCTION cancel_envelope();
CREATE FUNCTION cancel_steps() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE runs SET cancel_requested=true,
        status=CASE status WHEN 'queued' THEN 'cancelled' ELSE status END,
        progress=CASE status WHEN 'queued' THEN 'Cancelled' ELSE 'Stopping…' END,
        finished_at=CASE status WHEN 'queued' THEN now() ELSE finished_at END
    WHERE parent_run=NEW.id AND status IN ('queued','running') AND NOT cancel_requested;
    RETURN NULL;
END $$;
CREATE TRIGGER cancel_steps AFTER UPDATE OF cancel_requested ON runs
    FOR EACH ROW WHEN (NEW.cancel_requested AND NOT OLD.cancel_requested
        AND NEW.delivery IS NOT NULL AND NEW.parent_run IS NULL)
    EXECUTE FUNCTION cancel_steps();

-- Updates count running steps, not envelopes. A sprint between steps, or
-- waiting on a person, keeps no update waiting; a queued step waits for
-- the update instead (src/scheduler.rs). Everything else counts as before.
CREATE OR REPLACE VIEW harness_work AS
    SELECT EXISTS(SELECT FROM runs WHERE
            (NOT conducted AND parent_run IS NULL AND (status IN ('queued','running') OR job_wake='pending' OR input_open))
            OR (conducted AND job_wake='pending')
            OR (parent_run IS NOT NULL AND status='running'))
        OR EXISTS(SELECT FROM background_jobs WHERE state IN ('queued','running'))
        OR EXISTS(SELECT FROM acceptance_checks WHERE status IN ('queued','running')) AS busy,
        (SELECT paused FROM machine_maintenance WHERE machine_id='00000000-0000-0000-0000-000000000001') AS paused;

CREATE OR REPLACE FUNCTION harness_busy(cli text) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM runs WHERE provider=cli AND (
            (NOT conducted AND parent_run IS NULL AND (status IN ('queued','running') OR job_wake='pending' OR input_open))
            OR (conducted AND job_wake='pending')
            OR (parent_run IS NOT NULL AND status='running')))
        OR EXISTS(SELECT FROM background_jobs WHERE state IN ('queued','running'))
        OR EXISTS(SELECT FROM acceptance_checks WHERE status IN ('queued','running'))
$$;
