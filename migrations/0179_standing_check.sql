-- A default branch that came in without touching the work's files leaves its
-- passing check valid (`sync.checked`, src/delivery/sync.rs). The receipts
-- keep the tree they were made on, so they are held against that round.

-- The round whose check speaks for the last one: itself, or the earlier round
-- that ran the very same check. NULL when the record names no such round.
CREATE FUNCTION checked_round(plan jsonb) RETURNS jsonb LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN n IS NULL THEN rounds->-1
        WHEN n BETWEEN 1 AND jsonb_array_length(rounds)-1
            AND rounds->(n-1)->>'check'='passed' AND rounds->(n-1)#>'{sync,checked}' IS NULL
            AND coalesce(rounds->(n-1)->'checks','[]')=coalesce(rounds->-1->'checks','[]')
        THEN rounds->(n-1) END
    FROM (SELECT plan->'rounds' AS rounds,(plan#>>'{rounds,-1,sync,checked}')::integer AS n) latest
$$;

-- Changed in place, so what a neighbouring migration did to them stays.
DO $$
DECLARE
    version text := pg_get_functiondef('reviewed_version(runs)'::regprocedure);
    handoff text := pg_get_functiondef('git_handoff(runs,uuid,boolean)'::regprocedure);
    named text := 'named_checks_sound(r.named_checks,r.delivery#>''{rounds,-1}'')';
    sound text := 'check_sound(last_round)';
BEGIN
    IF position(named IN version)=0 OR position(sound IN handoff)=0 THEN
        RAISE EXCEPTION 'reviewed_version or git_handoff is no longer what this migration expects';
    END IF;
    EXECUTE replace(version,named,'named_checks_sound(r.named_checks,checked_round(r.delivery))');
    EXECUTE replace(handoff,sound,sound||' AND check_sound(checked_round(plan))');
END $$;
