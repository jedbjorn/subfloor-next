-- A turn's position counts earlier queued work the operator can see here.
CREATE OR REPLACE FUNCTION run_clock(r runs) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'queued_ms',run_ms(r.created_at), 'started_ms',run_ms(r.started_at),
        'ended_ms',run_ms(r.finished_at), 'interrupted',r.interrupted,
        'check',r.verify<>'','jobs',(
            SELECT jsonb_build_object('active',bool_or(state IN ('queued','running')),
                'ended_ms',run_ms(max(finished_at))) FROM background_jobs WHERE source_run=r.id
        ),
        'ahead',CASE WHEN r.status='queued' THEN (
            SELECT count(*) FROM conversations here
            JOIN conversations other ON other.owner_login=here.owner_login
                AND other.project_id IS NOT DISTINCT FROM here.project_id
            JOIN runs q ON q.conversation_id=other.id
            WHERE here.id=r.conversation_id
                AND (here.project_id IS NULL OR EXISTS(
                    SELECT FROM members m WHERE m.project_id=here.project_id AND m.login=here.owner_login))
                AND q.parent_run IS NULL AND q.status='queued' AND (q.created_at,q.id)<(r.created_at,r.id)
        ) END,
        'held',CASE WHEN r.status='queued' THEN r.held END,
        'milestones',r.milestones, 'forecast',r.forecast)
$$;
