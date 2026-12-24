-- One feature's evidence as this person reads it: the project's measurements
-- and their own files. $1 project, $2 feature, $3 login, $4 the owner's name.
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
    'measurements',coalesce((SELECT jsonb_agg(jsonb_build_object(
            'id',m.id,'number',m.number,'title',m.title,'body',m.body,'commit',m.commit_id,
            'machine',m.machine,'repeat',m.repeat_how,'source',m.source,'measured_on',m.measured_on,
            'added_at',m.added_at,'via',m.added_via,
            'added_by',credit(m.added_by,NULL,(SELECT sole_member($1)),$4),
            'spec',(SELECT jsonb_build_object('id',d.id,'number',n.number,'title',d.title)
                FROM documents d JOIN document_numbers n ON n.document_id=d.id WHERE d.id=m.spec_id))
        ORDER BY m.measured_on,m.number)
        FROM measurements m WHERE m.project_id=$1 AND m.feature_id=$2),'[]'),
    'files',coalesce((SELECT jsonb_agg(
            output_info(x.id,x.name,x.kind,x.expires_at,x.kept_at,x.drive_round,x.size,x.finished)
            || jsonb_build_object('run_id',x.run_id,'conversation_id',x.conversation_id)
        ORDER BY x.created_at,x.name,x.id) FROM files x),'[]'),
    -- Null while the work goes on.
    'deletes_at',(SELECT nullif(min(expires_at),'infinity') FROM files WHERE moved_to IS NULL))
FROM features f WHERE f.project_id=$1 AND f.id=$2
