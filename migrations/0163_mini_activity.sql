-- An answer after a temporary worker has finished is a continuation
-- in its own checkout. Distinguish it from a person's later named work.
ALTER TABLE runs ADD COLUMN mini_return uuid REFERENCES runs ON DELETE SET NULL
    CHECK (mini_return IS NULL OR (kind='ask' AND parent_run IS NULL));
CREATE INDEX mini_returns ON runs(mini_return) WHERE mini_return IS NOT NULL;

-- Keep the existing worker counts, adding temporary returns on their
-- original launch. Waiting on a command is outstanding but not executing.
ALTER VIEW subagent_activity RENAME TO worker_activity;
CREATE VIEW subagent_activity AS
    SELECT work_id,sum(running)::int AS running,sum(outstanding)::int AS outstanding
    FROM (
        SELECT * FROM worker_activity
        UNION ALL
        SELECT r.mini_return, (r.subagent_live AND NOT EXISTS (
            SELECT FROM pending_questions q WHERE q.run_id=r.id))::int, 1
        FROM runs r WHERE r.mini_return IS NOT NULL AND r.status IN ('queued','running')
    ) workers GROUP BY work_id;

-- Authorize once for each reader. Neither these rows nor the project list
-- need to read prompts, answers, progress logs or the transcript.
CREATE VIEW chat_activity AS
    SELECT a.owner_login,a.project_id,a.conversation_id,a.run_id,
           CASE WHEN l.id IS NOT NULL AND a.state='result' THEN l.role ELSE a.role END AS role,
           CASE WHEN l.id IS NOT NULL AND a.state='result' THEN l.lane
                -- A temporary worker does not take its launcher's numbered
                -- seat while it waits. The planner's conclusion still does.
                WHEN l.id IS NOT NULL AND a.role<>'PLN' AND a.state IN ('queued','paused') THEN NULL
                ELSE a.lane END AS lane,
           a.state,a.detail,a.stage,a.created_at,a.source_id,l.id AS launch_chat
    FROM (
        SELECT q.owner_login,q.project_id,q.conversation_id,q.run_id,q.role,
               CASE WHEN q.role=c.role THEN coalesce(r.lane,c.lane)
                    ELSE (SELECT s.lane FROM runs s WHERE s.parent_run=r.id AND s.seat=q.role
                          AND s.started_at<=q.created_at AND (s.finished_at IS NULL OR s.finished_at>=q.created_at)
                          ORDER BY s.started_at DESC LIMIT 1) END AS lane,
               'needs'::text AS state,q.detail,NULL::text AS stage,q.created_at,q.source_id
        FROM chat_actions q LEFT JOIN conversations c ON c.id=q.conversation_id AND c.owner_login=q.owner_login
            AND c.project_id=q.project_id
        LEFT JOIN runs r ON r.id=q.run_id AND r.conversation_id=c.id
        WHERE q.role<>'OPS' AND (c.id IS NOT NULL OR q.conversation_id IS NULL)
        UNION ALL
        SELECT owner_login,project_id,conversation_id,run_id,role,lane,'result',kind,NULL,created_at,id
        FROM unseen_results
        UNION ALL
        SELECT owner_login,project_id,conversation_id,run_id,role,lane,state,kind,stage,created_at,source_id
        FROM work_activity
    ) a JOIN members m ON m.project_id=a.project_id AND m.login=a.owner_login
    -- A temporary mini-sprint can have a separate, unnumbered checkout.
    -- The launch card on its original chat links to that transcript.
    -- Count its result once, keep its receipt and actual steps in place.
    LEFT JOIN LATERAL (
        SELECT source.id,source.role,coalesce(origin.lane,source.lane) AS lane
        FROM launch_proposals p JOIN runs origin ON origin.id=p.run_id
        JOIN conversations source ON source.id=origin.conversation_id
        JOIN runs e ON e.id=p.launched_run JOIN conversations c ON c.id=e.conversation_id
        JOIN runs actual ON actual.id=a.run_id AND actual.conversation_id=c.id
        WHERE p.launched_run=coalesce(actual.mini_return,actual.id) AND e.temporary_mini
          AND c.id=a.conversation_id AND c.role='DEV'
          AND source.owner_login=a.owner_login AND source.project_id=a.project_id
          AND source.role IN ('DEV','PLN') AND coalesce(origin.lane,source.lane) IS NOT NULL
        LIMIT 1
    ) l ON true;
