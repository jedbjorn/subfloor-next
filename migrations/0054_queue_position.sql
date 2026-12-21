-- The host runs one turn or integration check at a time. The check worker
-- goes first unless a queued run has a strictly earlier (created_at,id).
-- Only the combined count belongs in an operator's clock.
CREATE OR REPLACE FUNCTION run_clock(r runs) RETURNS jsonb LANGUAGE sql STABLE AS $$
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
        ) + (
            SELECT count(*) FROM acceptance_checks a WHERE a.status='running' OR
                (a.status='queued' AND (a.created_at,a.id)<=(r.created_at,r.id))
        ) END, 'milestones',r.milestones, 'forecast',r.forecast)
$$;
