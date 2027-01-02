CREATE OR REPLACE FUNCTION check_sound(round jsonb) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(round->>'check'='passed' OR round @> '{"check":"unavailable","verdict":"approved"}' OR (round->>'check'='failed'
        AND round->>'verdict'='approved' AND round#>>'{unrelated,why}' ~ '[^[:space:]]'),false)
$$;

-- The configured checks of a round, in their order on its tree: all passed,
-- or judged as above.
CREATE OR REPLACE FUNCTION named_checks_sound(wanted jsonb, round jsonb) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(round @> '{"check":"unavailable","verdict":"approved"}',false)
        OR named_checks_passed(wanted,round->'checks',round->>'tree')
        OR (round->>'check'='failed' AND check_sound(round) AND CASE
            WHEN coalesce(wanted,'[]')='[]' THEN coalesce(round->'checks','[]')='[]'
            WHEN jsonb_typeof(wanted)='array' AND jsonb_typeof(round->'checks')='array'
            THEN jsonb_array_length(round->'checks')=1+jsonb_array_length(wanted)
             AND NOT EXISTS (
                SELECT FROM jsonb_array_elements(round->'checks') WITH ORDINALITY AS receipts(item,n)
                WHERE (item->>'status' IN ('passed','failed','skipped') AND item->>'tree'=round->>'tree'
                    AND item->>'label'=CASE WHEN n=1 THEN 'Verification'
                        ELSE wanted->(n::int-2)->>'label' END) IS NOT TRUE)
            ELSE false END)
$$;


-- Maintenance still needs verification on its registered target.
DO $$
DECLARE
    version text := pg_get_functiondef('reviewed_version(runs)'::regprocedure);
    handoff text := pg_get_functiondef('git_handoff(runs,uuid,boolean)'::regprocedure);
    named text := 'named_checks_sound(r.named_checks,checked_round(r.delivery))';
    sound text := 'check_sound(last_round) AND check_sound(checked_round(plan))';
BEGIN
    IF position(named IN version)=0 OR position(sound IN handoff)=0 THEN
        RAISE EXCEPTION 'reviewed_version or git_handoff no longer contains its verification guard';
    END IF;
    EXECUTE replace(version,named,named ||
        ' AND (r.delivery->>''maintenance_base'' IS NULL OR r.delivery#>>''{rounds,-1,check}''<>''unavailable'')');
    EXECUTE replace(handoff,sound,sound ||
        ' AND (plan->>''maintenance_base'' IS NULL OR last_round->>''check''<>''unavailable'')');
END $$;
