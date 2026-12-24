-- REV may approve work whose check failed when it judges that the failure is
-- not from this change (`unrelated` on the round). The round keeps "failed",
-- so the record says what happened, and the approval counts like any other.
CREATE FUNCTION check_sound(round jsonb) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(round->>'check'='passed' OR (round->>'check'='failed'
        AND round->>'verdict'='approved' AND round#>>'{unrelated,why}' ~ '[^[:space:]]'),false)
$$;

-- The configured checks of a round, in their order on its tree: all passed,
-- or judged as above.
CREATE FUNCTION named_checks_sound(wanted jsonb, round jsonb) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    SELECT named_checks_passed(wanted,round->'checks',round->>'tree')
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

-- Changed in place, so what a neighbouring migration did to them stays.
DO $$
DECLARE
    version text := pg_get_functiondef('reviewed_version(runs)'::regprocedure);
    handoff text := pg_get_functiondef('git_handoff(runs,uuid,boolean)'::regprocedure);
    checks text := 'named_checks_passed(r.named_checks,r.delivery#>''{rounds,-1,checks}'',r.delivery#>>''{rounds,-1,tree}'')';
    latest text := 'last_round @> ''{"has_patch":true,"check":"passed","verdict":"approved"}''';
    earlier text := 'rounds->(kept-1) @> ''{"check":"passed","verdict":"approved"}''';
BEGIN
    IF position(checks IN version)=0 OR position(latest IN handoff)=0 OR position(earlier IN handoff)=0 THEN
        RAISE EXCEPTION 'reviewed_version or git_handoff is no longer what this migration expects';
    END IF;
    EXECUTE replace(version,checks,'named_checks_sound(r.named_checks,r.delivery#>''{rounds,-1}'')');
    handoff := replace(handoff,latest,'last_round @> ''{"has_patch":true,"verdict":"approved"}'' AND check_sound(last_round)');
    EXECUTE replace(handoff,earlier,'rounds->(kept-1) @> ''{"verdict":"approved"}'' AND check_sound(rounds->(kept-1))');
END $$;

-- A test that fails without anyone's doing is met by more than one run: each
-- names the one flag for it.
ALTER TABLE delivery_flags DROP CONSTRAINT delivery_flags_flag_id_key;
CREATE INDEX delivery_flags_flag_id ON delivery_flags (flag_id);
