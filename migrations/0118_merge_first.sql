-- A sprint or mini-sprint merges before PLN concludes it. Approved, checked
-- and verified, it waits in the stage "merging" with its run still open
-- (src/delivery/merge.rs), and its approval counts there as it does for work
-- that ended. Changed in place, so what a neighbouring migration did stays.
DO $$
DECLARE
    body text := pg_get_functiondef('git_handoff(runs,uuid,boolean)'::regprocedure);
    ended text := 'r.status<>''verified'' OR r.cancel_requested';
    finished text := 'r.finished_at IS NULL';
    planner text := 'IF plan->>''planner'' IS NULL THEN';
BEGIN
    IF position(ended IN body)=0 OR position(finished IN body)=0 OR position(planner IN body)=0 THEN
        RAISE EXCEPTION 'git_handoff is no longer what this migration expects';
    END IF;
    body := replace(body,ended,
        '(r.status<>''verified'' AND NOT (r.status=''running'' AND plan->>''stage''=''merging'')) OR r.cancel_requested');
    body := replace(body,finished,'(r.finished_at IS NULL AND r.status=''verified'')');
    body := replace(body,planner,
        'IF r.status=''running'' THEN
        RETURN jsonb_typeof(plan->''planner'')=''object'';
    END IF;
    '||planner);
    EXECUTE body;
END $$;

-- What waits for its merge, for the look after each change.
CREATE INDEX merging_work ON runs(created_at) WHERE status='running' AND delivery->>'stage'='merging';
