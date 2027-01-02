-- The switcher is private to the person. The header's existing roll-up is
-- independent. A reply, successful command or check is never a delivery here.
WITH facts AS MATERIALIZED (
    SELECT * FROM visible_activity WHERE owner_login=$1 AND ($2::uuid IS NULL OR project_id=$2)
), signals AS (
    SELECT f.project_id,f.state,f.role,f.lane,
           CASE WHEN f.state IN ('queued','running') AND EXISTS(
               SELECT FROM machine_waits w WHERE w.login=$1 AND w.run_id=f.run_id AND w.check_id IS NULL
           ) THEN 'machine_wait' ELSE f.detail END AS detail,
           f.stage,f.created_at,f.source_id::text AS source
    FROM facts f
    UNION ALL
    -- What waits beside the person's own chats, or stopped (`waiting`). A
    -- pause or a question of the same turn is in the facts already.
    SELECT w.project_id,CASE WHEN w.level='you' THEN 'needs' ELSE CASE w.detail WHEN 'paused' THEN 'paused' ELSE 'failed' END END,
           w.role,coalesce(r.lane,c.lane),CASE WHEN w.kind='stop' AND w.detail='paused' THEN r.kind ELSE w.detail END,
           NULL,w.created_at,w.source
    FROM waiting w LEFT JOIN runs r ON r.id=w.run_id LEFT JOIN conversations c ON c.id=w.conversation_id
    WHERE w.login=$1 AND w.project_id IS NOT NULL AND w.level IN ('you','stop') AND w.role IS DISTINCT FROM 'OPS'
      AND CASE w.level WHEN 'you' THEN NOT EXISTS(SELECT FROM facts a WHERE a.state='needs' AND a.source_id::text=w.source)
          ELSE w.kind<>'stop' OR NOT EXISTS(SELECT FROM facts a WHERE a.run_id=w.run_id AND a.state IN ('paused','needs')) END
    UNION ALL
    SELECT j.project_id,j.state,NULL,NULL,'job',NULL,j.created_at,'job-'||j.id
    FROM background_jobs j JOIN members m ON m.project_id=j.project_id AND m.login=j.owner_login
    WHERE j.owner_login=$1 AND j.state IN ('queued','running')
    UNION ALL
    SELECT a.project_id,a.status,NULL,NULL,
           CASE WHEN a.machine_wait_since IS NULL THEN 'check' ELSE 'machine_wait' END,NULL,a.created_at,'check-'||a.id
    FROM acceptance_checks a JOIN members m ON m.project_id=a.project_id AND m.login=a.login
    WHERE a.login=$1 AND a.status IN ('queued','running')
      AND NOT EXISTS (SELECT FROM acceptance_checks newer WHERE newer.run_id=a.run_id
          AND newer.login=a.login AND (newer.created_at,newer.id)>(a.created_at,a.id))
), ranked AS (
    SELECT *,row_number() OVER (PARTITION BY project_id,state ORDER BY created_at DESC,source,detail) AS n
    FROM signals
    WHERE ($2::uuid IS NULL OR project_id=$2) AND ($3::text IS NULL OR state=$3)
), grouped AS (
    SELECT project_id,state,count(*) AS total,
        -- Invalidate an open page if the underlying items change between
        -- reads, even when a new item has taken the place of an old one.
        CASE WHEN count(*)>100 THEN sum(hashtext(concat_ws('/',n,source,detail,stage,role,lane)))::text END AS revision,
        jsonb_agg(jsonb_strip_nulls(jsonb_build_object('role',role,'lane',lane,'detail',detail,'stage',stage))
            ORDER BY n) FILTER (WHERE n>$4::bigint AND n<=$4+100) AS items
    FROM ranked GROUP BY project_id,state
), projects AS (
    SELECT project_id,jsonb_object_agg(state,jsonb_build_object(
        'total',total,'items',coalesce(items,'[]'),'revision',revision)) AS groups
    FROM grouped GROUP BY project_id
)
SELECT coalesce(jsonb_object_agg(project_id,groups),'{}') FROM projects
