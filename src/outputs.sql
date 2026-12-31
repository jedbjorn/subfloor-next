-- Scope both usage and the page to the operator's current membership. Keep
-- bytes and large run fields out of the sort, and format just one page.
WITH mine AS MATERIALIZED (
    SELECT o.id,o.run_id,o.name,o.drive_round,o.kind,o.kept_at,o.expires_at,octet_length(o.bytes) AS size,
           r.conversation_id,r.created_at,r.kind AS run_kind,coalesce(work_of(r.job_parent),r.id) AS work_id,
           r.status NOT IN ('queued','running') AS finished,
           o.kept_at IS NULL AND o.expires_at<=statement_timestamp()+interval '24 hours' AS soon
    FROM outputs o JOIN runs r ON r.id=o.run_id
    JOIN conversations c ON c.id=r.conversation_id
    WHERE o.acceptance_id IS NULL AND c.project_id=$1 AND c.owner_login=$2 AND o.bytes IS NOT NULL
      AND (o.kept_at IS NOT NULL OR o.expires_at>statement_timestamp())
), matches AS (
    SELECT * FROM mine WHERE ($3::text IS NULL OR kind=$3)
      AND ($4::text IS NULL OR ($4='kept' AND kept_at IS NOT NULL)
        OR ($4='expiring' AND kept_at IS NULL AND expires_at<'infinity') OR ($4='day' AND soon))
), page AS (
    SELECT * FROM matches
    ORDER BY CASE WHEN $5='size' THEN size END DESC,
             CASE WHEN $5='expires' AND kept_at IS NULL THEN expires_at END ASC NULLS LAST,
             created_at DESC,id DESC
    LIMIT $6 OFFSET $7
)
SELECT jsonb_build_object(
    'items',coalesce((SELECT jsonb_agg(
        output_info(p.id,p.name,p.kind,p.expires_at,p.kept_at,p.drive_round,p.size,p.finished)
        || jsonb_build_object('run_id',p.run_id,'conversation_id',p.conversation_id,
                              'run_kind',p.run_kind,'created_at',p.created_at)
        || coalesce((SELECT jsonb_build_object('work_ref',w.work_ref,'feature_ref',w.feature_ref)
                     FROM work_references w WHERE w.run_id=p.work_id AND w.conversation_id=p.conversation_id
                       AND w.project_id=$1 AND w.owner_login=$2),'{}'::jsonb)) FROM page p),'[]'),
    'total',(SELECT count(*) FROM matches),
    'usage',(SELECT jsonb_build_object(
        'count',count(*),'bytes',coalesce(sum(size),0),
        'kept_count',count(*) FILTER(WHERE kept_at IS NOT NULL),
        'kept_bytes',coalesce(sum(size) FILTER(WHERE kept_at IS NOT NULL),0),
        'day_count',count(*) FILTER(WHERE soon),
        'day_bytes',coalesce(sum(size) FILTER(WHERE soon),0),
        'next_expiry',min(expires_at) FILTER(WHERE kept_at IS NULL AND expires_at<'infinity')) FROM mine))
FROM members WHERE project_id=$1 AND login=$2
