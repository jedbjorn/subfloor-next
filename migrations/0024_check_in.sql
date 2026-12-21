-- Only a newly completed lead can raise a question. Never reinterpret saved
-- answers on upgrade. Setting it aside leaves the original answer intact.
ALTER TABLE runs
    ADD COLUMN question text CHECK (question IS NULL OR
        (status='blocked' AND NOT cancel_requested AND length(question) BETWEEN 1 AND 360)),
    ADD COLUMN question_set_aside boolean NOT NULL DEFAULT false;
CREATE INDEX open_questions ON runs(conversation_id)
    WHERE question IS NOT NULL AND NOT question_set_aside;
CREATE INDEX recent_problems ON runs(finished_at DESC)
    WHERE status IN ('failed','blocked') AND NOT cancel_requested AND question IS NULL;

-- A newer turn of *any* status supersedes this one, even while queued.
-- The anti-join lets the frequent badge count start at open_questions and
-- check recency without walking every chat or reading any transcript.
CREATE VIEW check_in AS
    SELECT c.owner_login,c.project_id,c.id AS conversation_id,c.title,c.role,
           r.id,r.kind,r.status,r.progress,r.question,r.cancel_requested,
           coalesce(r.finished_at,r.started_at,r.created_at) AS updated_at
    FROM conversations c JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    JOIN runs r ON r.conversation_id=c.id
    WHERE NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=c.id
              AND (newer.created_at,newer.id)>(r.created_at,r.id))
      AND NOT r.question_set_aside
      AND (r.status IN ('queued','running') OR r.question IS NOT NULL
           OR (r.status IN ('blocked','failed') AND NOT r.cancel_requested
               AND r.question IS NULL AND r.finished_at>now()-interval '24 hours'));
