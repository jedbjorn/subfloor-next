-- What teammates' Builds and Sprints are on now, for one member ($1 project,
-- $2 reader, $3 the owner's name). Only the person, the roadmap feature and
-- the stage: nothing here reads a prompt, a title, an answer or a progress
-- line, and work without a feature says only its kind.
SELECT jsonb_build_object('by',CASE w.owner_login WHEN 'local' THEN $3 ELSE w.owner_login END,
    'kind',w.kind,'stage',w.stage,'feature',feature_reference($1,w.feature_id),'started_at',to_char(w.started_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS"Z"'))
FROM (
    SELECT c.owner_login,r.feature_id,coalesce(r.started_at,r.created_at) AS started_at,
        CASE WHEN r.kind='sprint' THEN 'sprint' WHEN l.label='Mini-sprint' THEN 'mini-sprint' ELSE 'build' END AS kind,
        CASE WHEN r.status='blocked' THEN CASE
                 WHEN s.at='limited' OR r.resume_at IS NOT NULL OR r.limited->>'choice'='close' THEN 'paused'
                 WHEN s.at='escalated' OR r.reserve_held
                     OR (r.question IS NOT NULL AND NOT r.question_set_aside) THEN 'waiting' END
             WHEN r.status='queued' THEN 'queued'
             WHEN EXISTS(SELECT FROM pending_questions q WHERE q.run_id=r.id)
                 OR (NOT r.input_open AND EXISTS(SELECT FROM questions q WHERE q.run_id=r.id AND q.status='open' AND q.due_at>now())) THEN 'waiting'
             WHEN r.delivery IS NULL THEN 'building'
             ELSE CASE WHEN s.at IN ('planning','correcting') THEN 'planning'
                 WHEN s.at IN ('checking','driving','review') THEN 'review'
                 WHEN s.at IN ('development','repair','resuming','continuing') THEN 'building'
                 WHEN s.at='limited' THEN 'paused'
                 ELSE 'finishing' END END AS stage
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    LEFT JOIN work_labels l ON l.run_id=r.id
    CROSS JOIN LATERAL (SELECT r.delivery->>'stage' AS at) s
    WHERE r.status IN ('queued','running','blocked') AND r.kind IN ('build','sprint') AND NOT r.cancel_requested
      AND r.sprint_run IS NULL
      AND c.project_id=$1 AND c.owner_login<>$2
      AND EXISTS(SELECT FROM members WHERE project_id=$1 AND login=$2)
      -- Work that stopped waits for its person only while nothing follows it.
      -- At a usage limit it goes on by itself.
      AND (r.status<>'blocked' OR r.resume_at IS NOT NULL OR NOT EXISTS(SELECT FROM runs newer WHERE newer.conversation_id=r.conversation_id
          AND (newer.created_at,newer.id)>(r.created_at,r.id)))
) w WHERE w.stage IS NOT NULL ORDER BY w.started_at DESC LIMIT 100
