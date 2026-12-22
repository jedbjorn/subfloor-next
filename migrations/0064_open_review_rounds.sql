-- Review rounds are open-ended: REV and repairs continue until approval, an
-- early stall or failure, or the operator stops at an escalation. Usage
-- steps keep their names; every review after the second is a recheck2.
ALTER TABLE run_inputs DROP CONSTRAINT IF EXISTS run_inputs_round_check;
ALTER TABLE run_inputs ADD CONSTRAINT run_inputs_round_check CHECK (round >= 1);

-- A sprint can authorize up to ten DEV units.
ALTER TABLE run_inputs DROP CONSTRAINT IF EXISTS run_inputs_unit_check;
ALTER TABLE run_inputs ADD CONSTRAINT run_inputs_unit_check
    CHECK (unit IS NULL OR (unit BETWEEN 1 AND 10 AND stage = 'development' AND round = 1));
ALTER TABLE model_usage DROP CONSTRAINT model_usage_step_check;
ALTER TABLE model_usage ADD CONSTRAINT model_usage_step_check CHECK (
    step IN ('plan','lead','review','repair','recheck','repair2','recheck2','conclusion',
             'unit1','unit2','unit3','unit4','unit5','unit6','unit7','unit8','unit9','unit10')
);

-- A saved allowance of two repairs now reads as automatic repair on.
UPDATE delivery_defaults SET policies=(
    SELECT jsonb_object_agg(key, CASE WHEN jsonb_typeof(value)='object' AND (value->>'repairs')::int>1
        THEN jsonb_set(value,'{repairs}','1') ELSE value END)
    FROM jsonb_each(policies))
WHERE EXISTS (SELECT FROM jsonb_each(policies) WHERE jsonb_typeof(value)='object' AND (value->>'repairs')::int>1);

CREATE OR REPLACE FUNCTION git_handoff(r runs, project uuid, check_media boolean DEFAULT false)
RETURNS boolean LANGUAGE plpgsql STABLE AS $$
DECLARE
    plan jsonb := r.delivery;
    rounds jsonb := plan->'rounds';
    last_round jsonb := rounds->-1;
    drive jsonb := last_round->'drive';
BEGIN
    IF r.review_fingerprint IS NULL OR r.status<>'verified' OR r.cancel_requested
        OR r.interrupted OR r.finished_at IS NULL OR r.question IS NOT NULL
        OR octet_length(r.diff) NOT BETWEEN 1 AND 2097152 THEN
        RETURN false;
    END IF;
    IF (r.review_fingerprint=reviewed_version(r)
        AND last_round @> '{"has_patch":true,"check":"passed","verdict":"approved"}'
        AND last_round->>'evidence' ~ '[^[:space:]]'
        AND r.verify<>'' AND r.verification<>'' AND r.verification=last_round->>'verification'
        AND EXISTS (
            SELECT FROM model_usage u WHERE u.run_id=r.id
                AND u.step=CASE jsonb_array_length(rounds) WHEN 1 THEN 'review' WHEN 2 THEN 'recheck' ELSE 'recheck2' END
                AND u.route->>'provider'=last_round#>>'{reviewer,provider}')) IS NOT TRUE THEN
        RETURN false;
    END IF;
    IF plan->>'live_drive' IS NOT NULL THEN
        IF (drive->'passed'='true' AND drive->>'log'<>'' AND jsonb_typeof(drive->'proofs')='array')
            IS NOT TRUE THEN RETURN false; END IF;
        IF EXISTS (
            SELECT FROM jsonb_array_elements(drive->'proofs') proof WHERE NOT EXISTS (
                SELECT FROM outputs o WHERE o.run_id=r.id AND o.drive_round=jsonb_array_length(rounds)
                  AND o.id::text=proof->>'id' AND o.name=proof->>'name' AND o.kind=proof->>'kind'
                  AND (NOT check_media OR o.expires_at<=statement_timestamp()
                       OR encode(sha256(o.bytes),'hex')=proof->>'sha256'))
        ) THEN RETURN false; END IF;
    END IF;
    IF plan->>'planner' IS NULL THEN
        RETURN coalesce(plan->>'stage'='approved',false);
    END IF;
    RETURN EXISTS (
        SELECT FROM delivery_documents d
        JOIN documents spec ON spec.id=d.spec_id AND spec.project_id=project AND spec.frozen
        JOIN documents guide ON guide.id=d.doc_id AND guide.project_id=project
        WHERE d.run_id=r.id AND r.kind='sprint' AND plan->>'stage'='concluded'
          AND plan#>'{plan,feasible}'='true' AND plan#>>'{plan,spec}'=spec.body
          AND plan#>>'{conclusion,spec_id}'=d.spec_id::text
          AND plan#>>'{conclusion,doc_id}'=d.doc_id::text);
END $$;
