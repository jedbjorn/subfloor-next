-- The switcher is private to the person. The header's existing roll-up is
-- independent. A reply, successful command or check is never a delivery here.
WITH facts AS MATERIALIZED (
    SELECT * FROM chat_activity WHERE owner_login=$1 AND ($2::uuid IS NULL OR project_id=$2)
), signals AS (
    SELECT project_id,state,role,lane,detail,stage,created_at,source_id::text AS source
    FROM facts
    UNION ALL
    -- Close clears the timer, so work_activity no longer supplies the pause.
    -- Keep Check in's latest-turn and dismissal rules.
    SELECT i.project_id,CASE WHEN r.limited->>'choice'='close' THEN 'paused' ELSE 'failed' END,
           i.role,coalesce(r.lane,c.lane),CASE WHEN r.limited->>'choice'='close' THEN i.kind ELSE i.status END,
           NULL,i.updated_at,i.id::text
    FROM check_in i JOIN runs r ON r.id=i.id JOIN conversations c ON c.id=i.conversation_id
    WHERE i.owner_login=$1 AND i.project_id IS NOT NULL AND i.role<>'OPS'
      AND i.status IN ('failed','blocked') AND i.question IS NULL
      AND NOT EXISTS(SELECT FROM facts a WHERE a.run_id=i.id AND a.state IN ('paused','needs'))
    UNION ALL
    SELECT j.project_id,CASE WHEN j.state IN ('queued','running') THEN j.state ELSE 'failed' END,
           NULL,NULL,'job',NULL,j.created_at,'job-'||j.id
    FROM background_jobs j JOIN members m ON m.project_id=j.project_id AND m.login=j.owner_login
    LEFT JOIN runs r ON r.id=j.source_run
    WHERE j.owner_login=$1 AND (j.state IN ('queued','running')
        OR (j.finished_at>now()-interval '24 hours' AND j.state IN ('failed','timed_out','lost')
            AND coalesce(r.job_wake,'off') IN ('off','skipped')))
    UNION ALL
    SELECT a.project_id,CASE WHEN a.status IN ('queued','running') THEN a.status ELSE 'failed' END,
           NULL,NULL,'check',NULL,a.created_at,'check-'||a.id
    FROM acceptance_checks a
    JOIN members m ON m.project_id=a.project_id AND m.login=a.login
    JOIN runs r ON r.id=a.run_id
    JOIN conversations c ON c.id=r.conversation_id AND c.project_id=a.project_id AND c.owner_login=a.login
    WHERE a.login=$1 AND (a.status IN ('queued','running')
        OR (a.status IN ('failed','blocked') AND NOT a.cancel_requested AND a.finished_at>now()-interval '24 hours'))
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
