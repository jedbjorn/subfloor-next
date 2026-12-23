-- New work is planned with PLN: a Solo project has one PLN seat too, and a
-- mini-sprint ends with PLN's conclusion like a sprint.
CREATE OR REPLACE FUNCTION team_size(mode text, role text) RETURNS integer LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE role
        WHEN 'PLN' THEN CASE mode WHEN 'large' THEN 2 ELSE 1 END
        WHEN 'DEV' THEN CASE mode WHEN 'small' THEN 2 WHEN 'large' THEN 4 ELSE 1 END
        WHEN 'REV' THEN CASE mode WHEN 'large' THEN 3 ELSE 1 END
        ELSE 0 END
$$;
SELECT resize_team(id) FROM projects;

-- A mini-sprint names a planner and says its spec was agreed before launch:
-- no planning turn, no documents. One from before has no planner and keeps
-- ending with REV's approval.
ALTER TABLE runs DROP CONSTRAINT reviewed_delivery;
ALTER TABLE runs ADD CONSTRAINT reviewed_delivery CHECK (delivery IS NULL OR
    (kind IN ('sprint','build') AND NOT wake_on_jobs AND job_parent IS NULL AND verify<>''
        AND (kind='sprint' OR delivery->>'planner' IS NULL
             OR coalesce(delivery->>'agreed'='true',false))));

-- A DEV or REV that finds the work belongs to another role offers to take it
-- there (src/handoff.rs). One per turn. It starts nothing: the person opens
-- the new chat with this as a draft they can edit.
CREATE TABLE handoff_offers (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('PLN','DEV')),
    what text NOT NULL CHECK (length(what) BETWEEN 1 AND 400),
    notes text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);

-- What a chat shows on the turn that offered. A later offer replaces it.
CREATE FUNCTION handoff_offer_item(turn uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object('to',o.role,'what',o.what,'notes',o.notes,'replaced',EXISTS(
        SELECT FROM handoff_offers n JOIN runs later ON later.id=n.run_id
        WHERE later.conversation_id=r.conversation_id AND (later.created_at,later.id)>(r.created_at,r.id)))
    FROM handoff_offers o JOIN runs r ON r.id=o.run_id WHERE o.run_id=turn
$$;

-- As in 0096, and a mini-sprint PLN concluded is approved work.
CREATE OR REPLACE FUNCTION git_handoff(r runs, project uuid, check_media boolean DEFAULT false)
RETURNS boolean LANGUAGE plpgsql STABLE AS $$
DECLARE
    plan jsonb := r.delivery;
    rounds jsonb := plan->'rounds';
    last_round jsonb := rounds->-1;
    drive jsonb := last_round->'drive';
    -- The round REV judged, where its approval stands for a clean sync.
    kept integer := (last_round#>>'{sync,carried}')::integer;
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
                AND u.step=CASE coalesce(kept,jsonb_array_length(rounds)) WHEN 1 THEN 'review' WHEN 2 THEN 'recheck' ELSE 'recheck2' END
                AND u.route->>'provider'=last_round#>>'{reviewer,provider}')) IS NOT TRUE THEN
        RETURN false;
    END IF;
    IF kept IS NOT NULL AND (kept BETWEEN 1 AND jsonb_array_length(rounds)-1
        AND rounds->(kept-1) @> '{"check":"passed","verdict":"approved"}'
        AND rounds#>(ARRAY[(kept-1)::text,'reviewer'])=last_round->'reviewer'
        AND NOT EXISTS (SELECT FROM jsonb_array_elements(rounds) WITH ORDINALITY x(round,n)
            WHERE n>kept AND (round#>>'{sync,carried}')::integer IS DISTINCT FROM kept)) IS NOT TRUE THEN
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
    IF plan->>'agreed'='true' THEN
        RETURN coalesce(r.kind='build' AND plan->>'stage'='concluded'
            AND jsonb_typeof(plan->'conclusion')='object',false);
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
