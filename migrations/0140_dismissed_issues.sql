-- A failed or blocked turn its owner dismissed from Check in. It names that one
-- failure by its finish time: the same turn failing again shows again.
ALTER TABLE runs ADD COLUMN issue_dismissed timestamptz;

CREATE OR REPLACE VIEW check_in AS
    SELECT c.owner_login,c.project_id,c.id AS conversation_id,c.title,c.role,
           r.id,r.kind,r.status,r.progress,r.question,r.cancel_requested,
           coalesce(r.finished_at,r.started_at,r.created_at) AS updated_at
    FROM conversations c JOIN runs r ON r.conversation_id=c.id
    LEFT JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE (m.login IS NOT NULL OR (c.project_id IS NULL AND c.role='OPS' AND c.owner_login='local'))
      AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=c.id
              AND (newer.created_at,newer.id)>(r.created_at,r.id))
      AND NOT r.question_set_aside
      AND (r.status IN ('queued','running') OR r.question IS NOT NULL
           OR (r.status IN ('blocked','failed') AND NOT r.cancel_requested
               AND r.question IS NULL AND r.finished_at>now()-interval '24 hours'
               AND r.issue_dismissed IS DISTINCT FROM r.finished_at));
