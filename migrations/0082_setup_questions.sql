-- An admin's ADM Ask can carry a setup grant and still ask a live question.
CREATE OR REPLACE VIEW question_turns AS
    SELECT r.id AS run_id,c.id AS conversation_id,c.owner_login,c.role,c.project_id,m.grant_id,
        r.input_invocation AS invocation,r.started_at,
        (r.delivery->>'timeout_seconds')::bigint AS timeout_seconds,
        r.delivery->>'stage' AS stage,jsonb_array_length(r.delivery->'rounds')+1 AS round,
        (r.delivery->>'active_unit')::int AS unit,
        CASE WHEN r.delivery->>'stage'='repair' THEN r.delivery#>>'{repairer,provider}'
             WHEN r.delivery->>'active_unit' IS NOT NULL THEN
                (r.delivery->'units'->((r.delivery->>'active_unit')::int-1))#>>'{developer,provider}'
             ELSE r.provider END AS provider
    FROM runs r JOIN conversations c ON r.conversation_id=c.id
    JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE r.status='running' AND r.input_open AND r.input_invocation IS NOT NULL
      AND NOT r.cancel_requested AND r.job_parent IS NULL
      AND (r.delivery IS NULL OR r.delivery->>'stage' IN ('development','repair'))
      AND r.delivery->>'maintenance_base' IS NULL;
