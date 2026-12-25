-- One feature's files as their owner reads them. $1 project, $2 feature,
-- $3 login.
WITH files AS (
    SELECT o.id,o.name,o.kind,o.kept_at,o.expires_at,o.drive_round,o.moved_to,
           octet_length(o.bytes) AS size,r.id AS run_id,r.created_at,r.conversation_id,
           r.status NOT IN ('queued','running') AS finished
    FROM outputs o JOIN runs r ON r.id=o.run_id JOIN conversations c ON c.id=r.conversation_id
    WHERE r.feature_id=$2 AND c.project_id=$1 AND c.owner_login=$3 AND o.evidence
      AND (o.moved_to IS NOT NULL OR o.bytes IS NOT NULL AND o.expires_at>statement_timestamp())
)
SELECT jsonb_build_object(
    'feature',feature_reference($1,f.id),
    'files',coalesce((SELECT jsonb_agg(
            output_info(x.id,x.name,x.kind,x.expires_at,x.kept_at,x.drive_round,x.size,x.finished)
            || jsonb_build_object('run_id',x.run_id,'conversation_id',x.conversation_id,'ran_at',x.created_at)
        ORDER BY x.created_at,x.name,x.id) FROM files x),'[]'),
    -- Null while the work goes on.
    'deletes_at',(SELECT nullif(min(expires_at),'infinity') FROM files WHERE moved_to IS NULL))
FROM features f WHERE f.project_id=$1 AND f.id=$2
