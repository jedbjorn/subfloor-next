-- Several model turns run at once (src/scheduler.rs). A queued turn holds no
-- seat and says why it waits; a turn takes a seat when the scheduler admits
-- it and gives it back when it ends.
ALTER TABLE runs ADD COLUMN lane integer CHECK (lane >= 1),
    ADD COLUMN held text;

-- seat_work (replaces 0065's view): only a running turn holds a seat, the
-- one it took at admission. The REV and PLN stages of a reviewed Build or a
-- sprint run inside that turn and hold no seat of their own until they
-- become turns of their own. choose_seat, close_drained_seats and
-- team_seats read this view unchanged.
-- seat_work begin
CREATE OR REPLACE VIEW seat_work AS
    SELECT c.project_id,c.role,r.lane,r.id AS run_id,r.conversation_id
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status='running' AND r.lane IS NOT NULL;
-- seat_work end

-- The owner's cap on turns at once. Empty: sized from the host's memory.
CREATE TABLE scheduler_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    max_turns integer CHECK (max_turns BETWEEN 1 AND 8)
);
INSERT INTO scheduler_settings DEFAULT VALUES;

-- Peak resident memory of the turn's processes, for tuning the defaults.
ALTER TABLE model_usage ADD COLUMN peak_rss_kb bigint CHECK (peak_rss_kb >= 0);

-- Nothing serialises turns any more: only earlier queued turns are ahead,
-- and a held turn carries its reason.
CREATE OR REPLACE FUNCTION run_clock(r runs) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'queued_ms',run_ms(r.created_at), 'started_ms',run_ms(r.started_at),
        'ended_ms',run_ms(r.finished_at), 'interrupted',r.interrupted,
        'check',r.verify<>'','jobs',(
            SELECT jsonb_build_object('active',bool_or(state IN ('queued','running')),
                'ended_ms',run_ms(max(finished_at))) FROM background_jobs WHERE source_run=r.id
        ),
        'ahead',CASE WHEN r.status='queued' THEN (
            SELECT count(*) FROM runs q WHERE q.status='queued' AND (q.created_at,q.id)<(r.created_at,r.id)
        ) END,
        'held',CASE WHEN r.status='queued' THEN r.held END,
        'milestones',r.milestones, 'forecast',r.forecast)
$$;

-- A CLI update waits for that CLI's turns only: queued or running, a job
-- follow-up still due, or a live question. Jobs and integration checks
-- still hold every update.
CREATE FUNCTION harness_busy(cli text) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM runs WHERE provider=cli
            AND (status IN ('queued','running') OR job_wake='pending' OR input_open))
        OR EXISTS(SELECT FROM background_jobs WHERE state IN ('queued','running'))
        OR EXISTS(SELECT FROM acceptance_checks WHERE status IN ('queued','running'))
$$;
