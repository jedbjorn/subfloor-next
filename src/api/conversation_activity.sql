-- Read authorized facts once. All of the person's chats contribute to an
-- agent, even if they are older than this page. Only the displayed chats
-- get per-chat details. Return one row per state, not one per delivery.
WITH facts AS MATERIALIZED (
    SELECT a.*,CASE state WHEN 'needs' THEN 1 WHEN 'result' THEN 2
        WHEN 'paused' THEN 3 WHEN 'running' THEN 4 ELSE 5 END AS priority
    FROM visible_activity a
    WHERE a.project_id=$1 AND a.owner_login=$2
), agents AS (
    SELECT *,row_number() OVER (PARTITION BY role,lane,state ORDER BY
        CASE WHEN detail IN ('question','command') THEN 0 ELSE 1 END,
        CASE WHEN state='queued' THEN created_at END,created_at DESC,source_id) AS n
    FROM facts WHERE role IS NOT NULL AND conversation_id IS NOT NULL
       AND (lane IS NOT NULL OR role='ADM' OR state IN ('needs','result'))
), firsts AS (
    SELECT a.*,CASE WHEN n=1 THEN jsonb_build_object('id',run_id,'conversation_id',conversation_id,
        'title',c.title,'kind',detail,'stage',stage,
        'subagents',CASE WHEN state='running' THEN (
            SELECT nullif(running,0) FROM subagent_activity WHERE work_id=a.run_id) END) END AS item
    FROM agents a LEFT JOIN conversations c ON a.n=1 AND c.id=coalesce(a.launch_chat,a.conversation_id)
), roster AS (
    SELECT jsonb_strip_nulls(jsonb_build_object('role',role,'lane',lane,
        'queued',count(*) FILTER(WHERE state='queued'),
        'paused',count(*) FILTER(WHERE state='paused'),
        'results',count(*) FILTER(WHERE state='result'),
        'work',(array_agg(item) FILTER(WHERE n=1 AND state='running'))[1],
        'next',(array_agg(item) FILTER(WHERE n=1 AND state='queued'))[1],
        'request',(array_agg(item) FILTER(WHERE n=1 AND state='needs'))[1],
        'result',(array_agg(item) FILTER(WHERE n=1 AND state='result'))[1],
        'pause',(array_agg(item) FILTER(WHERE n=1 AND state='paused'))[1])) AS entry
    FROM firsts GROUP BY role,lane
), visible AS (
    SELECT *,row_number() OVER (PARTITION BY chat,state ORDER BY
        CASE WHEN detail IN ('question','command') THEN 0 ELSE 1 END,created_at DESC,source_id) AS n,
        count(*) OVER (PARTITION BY chat,state) AS total
    FROM facts CROSS JOIN LATERAL (VALUES (conversation_id),(launch_chat)) AS links(chat)
    WHERE chat=ANY($3)
), chats AS (
    SELECT chat AS conversation_id,jsonb_agg(jsonb_strip_nulls(jsonb_build_object(
        'state',state,'detail',detail,'role',role,'lane',lane,'stage',stage,'count',total,
        'run',run_id)) ORDER BY priority) AS items
    FROM visible WHERE n=1 GROUP BY chat
)
SELECT coalesce((SELECT jsonb_agg(entry) FROM roster),'[]'),
       coalesce((SELECT jsonb_object_agg(conversation_id,items) FROM chats),'{}')
