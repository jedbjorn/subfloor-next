-- The original round and the operator's subsequent evidence have separate
-- clocks. Playback expiry does not invalidate a previously checked digest.
SELECT jsonb_build_object(
    'id',a.id,'status',a.status,'detail',a.detail,'cancel_requested',a.cancel_requested,
    'created_at',a.created_at,'finished_at',a.finished_at,
    'commit',a.commit_id,'base',a.source->'base','tree',a.source->'tree',
    'target',a.source->'target','github',a.source->'github','number',a.number,
    'merge',a.merge,'passed',a.passed,'log',a.log,'checks',a.checks,
    'drift',CASE
        WHEN a.source->'receipt' IS DISTINCT FROM $3::jsonb->'receipt' THEN 'The saved GitHub PR check changed.'
        WHEN a.source->'pause_revision' IS DISTINCT FROM $3::jsonb->'pause_revision' THEN 'The dev machine was paused.'
        WHEN a.source->'grant' IS DISTINCT FROM $3::jsonb->'grant' OR a.source->'role' IS DISTINCT FROM $3::jsonb->'role'
            THEN 'Your project access changed.'
        WHEN a.source IS DISTINCT FROM $3::jsonb THEN 'The project checkout or approval changed.'
    END,
    'drive',a.drive || jsonb_build_object('proofs',coalesce((
        SELECT jsonb_agg(proof || jsonb_build_object('expires_at',nullif(o.expires_at,'infinity'),
            'moved',o.moved_to IS NOT NULL,'available',
            coalesce((o.kept_at IS NOT NULL OR o.expires_at>statement_timestamp()) AND encode(sha256(o.bytes),'hex')=proof->>'sha256',false)))
        FROM jsonb_array_elements(a.drive->'proofs') proof
        LEFT JOIN outputs o ON o.id::text=proof->>'id' AND o.run_id=a.run_id AND o.acceptance_id=a.id
            AND o.name=proof->>'name' AND o.kind=proof->>'kind'
    ),'[]')),
    'decisions',coalesce((
        SELECT jsonb_agg(jsonb_build_object('id',d.id,'decision',d.decision,'confirmed_at',d.confirmed_at)
            ORDER BY d.confirmed_at DESC,d.id DESC)
        FROM acceptance_decisions d WHERE d.check_id=a.id AND d.login=a.login AND d.commit_id=a.commit_id
    ),'[]'))
FROM acceptance_checks a WHERE a.run_id=$1 AND a.login=$2 ORDER BY a.created_at DESC,a.id DESC LIMIT 20
