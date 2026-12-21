-- Old rows deliberately have no start time. created_at includes queue delay.
ALTER TABLE runs
    ADD COLUMN started_at timestamptz,
    ADD COLUMN interrupted boolean NOT NULL DEFAULT false,
    ADD COLUMN milestones jsonb NOT NULL DEFAULT '{}',
    ADD COLUMN forecast jsonb;

CREATE FUNCTION run_ms(t timestamptz) RETURNS bigint LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT floor(extract(epoch FROM t)*1000)::bigint
$$;

-- The check stage, for example, is saved both before and after the command.
-- Keep the first timestamp of each stage in each round in the same update
-- that advances the delivery. Dispatch itself starts the first stage.
CREATE FUNCTION run_mark(marks jsonb, stage text, n int) RETURNS jsonb
LANGUAGE sql STABLE STRICT AS $$
    SELECT jsonb_build_object(stage || n, run_ms(statement_timestamp())) || marks
$$;

-- A single worker dispatches in creation order. Never expose the other
-- assignments, their owners, or how long they have been waiting.
CREATE FUNCTION run_clock(r runs) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'queued_ms',run_ms(r.created_at), 'started_ms',run_ms(r.started_at),
        'ended_ms',run_ms(r.finished_at), 'interrupted',r.interrupted,
        'check',r.verify<>'','jobs',(
            SELECT jsonb_build_object('active',bool_or(state IN ('queued','running')),
                'ended_ms',run_ms(max(finished_at))) FROM background_jobs WHERE source_run=r.id
        ),
        'ahead',CASE WHEN r.status='queued' THEN (
            SELECT count(*) FROM runs q WHERE q.status='running' OR
                (q.status='queued' AND (q.created_at,q.id)<(r.created_at,r.id))
        ) END, 'milestones',r.milestones, 'forecast',r.forecast)
$$;

-- Both dispatch and the opt-in timing panel use precisely these outcomes.
-- The continuation, any pause for detached work and any human intervention
-- belong outside a single assignment estimate.
CREATE VIEW timed_deliveries AS
    SELECT r.* FROM runs r
    WHERE r.kind IN ('build','sprint') AND r.job_parent IS NULL AND r.job_wake='off'
      AND NOT r.cancel_requested AND NOT r.interrupted
      AND r.started_at >= r.created_at AND r.finished_at > r.started_at
      AND r.finished_at <= statement_timestamp()
      AND ((r.status='complete' AND r.kind='build' AND r.verify='' AND r.delivery IS NULL)
        OR (r.status='verified' AND r.verify<>'' AND
           (r.delivery IS NULL OR r.delivery->>'stage'=CASE WHEN r.delivery->>'planner' IS NULL
                THEN 'approved' ELSE 'concluded' END)));
CREATE INDEX timed_work ON runs (conversation_id,kind,finished_at DESC)
    WHERE started_at IS NOT NULL AND status IN ('complete','verified');
