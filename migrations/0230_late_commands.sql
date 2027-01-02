ALTER TABLE run_questions ADD COLUMN command_key bytea,
    ADD COLUMN late_run uuid REFERENCES runs ON DELETE SET NULL,
    ADD COLUMN late_allow boolean NOT NULL DEFAULT true,
    ADD COLUMN late_pending boolean NOT NULL DEFAULT false;

ALTER TABLE runs ADD COLUMN commands_open boolean NOT NULL DEFAULT false;
CREATE TRIGGER end_command_input AFTER UPDATE OF commands_open,status,cancel_requested ON runs
    FOR EACH ROW WHEN (OLD.commands_open AND (NOT NEW.commands_open OR NEW.status<>'running' OR NEW.cancel_requested))
    EXECUTE FUNCTION close_live_questions();

-- A conducted model step can ask about a shell command even when it
-- cannot take live edits to its assignment.
CREATE OR REPLACE VIEW question_turns AS
    SELECT r.id AS run_id,c.id AS conversation_id,c.owner_login,c.role,c.project_id,m.grant_id,
        r.input_invocation AS invocation,r.started_at,
        (r.delivery->>'timeout_seconds')::bigint AS timeout_seconds,
        r.delivery->>'stage' AS stage,jsonb_array_length(r.delivery->'rounds')+1 AS round,
        (r.delivery->>'active_unit')::int AS unit,
        coalesce((SELECT s.provider FROM runs s WHERE s.parent_run=r.id
                      AND s.status='running' AND s.seat IS NOT NULL
                  ORDER BY s.created_at DESC LIMIT 1),
          CASE WHEN r.delivery->>'stage'='repair' THEN r.delivery#>>'{repairer,provider}'
               WHEN r.delivery->>'active_unit' IS NOT NULL THEN
                    (r.delivery->'units'->((r.delivery->>'active_unit')::int-1))#>>'{developer,provider}'
               ELSE r.provider END) AS provider
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE r.status='running' AND (r.input_open OR r.commands_open) AND r.input_invocation IS NOT NULL
      AND NOT r.cancel_requested AND r.job_parent IS NULL
      AND (r.delivery IS NULL OR r.commands_open OR r.delivery->>'stage' IN ('development','repair'))
      AND r.delivery->>'maintenance_base' IS NULL;

-- Keep old questions in their chat history when that chat already moved on.
UPDATE runs r SET question_set_aside=true
WHERE r.status='blocked' AND r.question IS NOT NULL AND NOT r.question_set_aside
  AND EXISTS(SELECT FROM runs newer WHERE newer.conversation_id=r.conversation_id
      AND newer.live_drive IS NULL AND (newer.created_at,newer.id)>(r.created_at,r.id));

CREATE INDEX run_questions_late_pending ON run_questions(created_at) WHERE late_pending;
CREATE INDEX run_questions_late_run ON run_questions(late_run) WHERE late_run IS NOT NULL;

CREATE OR REPLACE VIEW check_in AS
    SELECT c.owner_login,c.project_id,c.id AS conversation_id,c.title,c.role,
           r.id,r.kind,r.status,r.progress,r.question,r.cancel_requested,
           coalesce(r.finished_at,r.started_at,r.created_at) AS updated_at,
           (r.status='blocked' AND r.reserve_held AND r.question IS NULL) AS reserve,
           (r.limited->>'choice'='close' OR r.resume_at IS NOT NULL) IS TRUE AS paused,
           r.sprint_item,r.sprint_run
    FROM conversations c JOIN runs r ON r.conversation_id=c.id
    LEFT JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE (m.login IS NOT NULL OR (c.project_id IS NULL AND c.role='OPS' AND c.owner_login='local'))
      AND ((r.question IS NOT NULL AND r.status='blocked' AND EXISTS(
              SELECT FROM run_questions q WHERE q.run_id=r.id AND q.grant_id=m.grant_id
                 AND q.status='expired' AND q.submitted_at IS NULL AND q.fields#>>'{0,header}'='Command'
                 AND starts_with(q.fields#>>'{0,question}',rtrim(r.question,'…'))))
          OR NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=c.id AND newer.live_drive IS NULL
              AND (newer.created_at,newer.id)>(r.created_at,r.id) OFFSET 0))
      AND NOT r.question_set_aside
      AND (r.status IN ('queued','running') OR r.question IS NOT NULL
           OR (r.status IN ('blocked','failed') AND NOT r.cancel_requested
               AND r.question IS NULL AND ((r.status='blocked' AND r.reserve_held) OR r.finished_at>now()-interval '24 hours')
               AND r.issue_dismissed IS DISTINCT FROM r.finished_at));
