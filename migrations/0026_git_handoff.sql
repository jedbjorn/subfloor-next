-- Only the reviewed delivery's final transaction records a fingerprint.
-- Bind the complete saved patch (including binary payloads), the exact DEV
-- result, role decisions and completion instant. This detects drift in the
-- server's own records. It is not a signature or a second copy of the proof.
ALTER TABLE runs ADD COLUMN review_fingerprint bytea;

CREATE FUNCTION reviewed_version(r runs) RETURNS bytea LANGUAGE sql STABLE AS $$
    SELECT sha256(convert_to(jsonb_build_array(
        r.id,c.id,c.project_id,c.owner_login,r.kind,extract(epoch FROM r.finished_at),
        r.machine_id,r.environment_revision,r.dev,r.packs,r.verify,r.verification,r.delivery,
        encode(sha256(convert_to(r.diff,'UTF8')),'hex')
    )::text,'UTF8'))
    FROM conversations c WHERE c.id=r.conversation_id
$$;

-- Review and download share an eligibility check. Avoid re-reading media
-- payloads on every chat refresh. Playback expiry after approval is normal.
CREATE FUNCTION git_handoff(r runs, project uuid, check_media boolean DEFAULT false)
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
                AND u.step=(ARRAY['review','recheck','recheck2'])[jsonb_array_length(rounds)]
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
