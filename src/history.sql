WITH conversation AS (
    -- Answers saved before 0.4 began with a host stamp. Replay only the answer.
    SELECT id,created_at,regexp_replace(answer,'^Advice only · no operations ran\n\n','')
        -- What reviewed work stopped to ask is no part of its answer.
        ||CASE WHEN status='blocked' AND delivery IS NOT NULL AND question<>'' THEN E'\n\nStopped to ask: '||question ELSE '' END AS answer,
        CASE WHEN limited->>'choice'='close' THEN '[Paused at a usage limit] '
             WHEN status IN ('failed','cancelled') OR (status='blocked' AND (delivery IS NOT NULL OR answer=''))
            THEN '[Stopped; files may be half edited] ' ELSE '' END||prompt||coalesce((
        SELECT string_agg((CASE WHEN i.decision THEN E'\n' ELSE E'\nOperator update: ' END)||i.body,'' ORDER BY i.created_at,i.position)
        FROM operator_updates i WHERE i.run_id=runs.id),'') AS prompt
    FROM runs WHERE conversation_id=$1 AND id<>$2 AND (answer<>'' OR status IN ('cancelled','failed','blocked'))
        -- ADM and a project's DevOps may summarize admin-only assignments. A restored or
        -- changed membership starts with the newly authorized facts alone.
        AND ((SELECT role<>'ADM' AND (role<>'OPS' OR project_id IS NULL) FROM conversations WHERE id=$1) OR EXISTS(
            SELECT FROM conversations c JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
            WHERE c.id=$1 AND (m.grant_id=runs.setup_grant OR split_part(session_scope,'/',2)=md5(m.grant_id::text))))
        AND status IN ('complete','verified','blocked','failed','cancelled')
), ranked AS (
    SELECT id, row_number() OVER w AS pos, count(*) OVER () AS total,
        (octet_length(prompt)+octet_length(answer)+24)::bigint AS full_size,
        sum(octet_length(prompt)+octet_length(answer)+24) OVER w AS running_size
    FROM conversation
    WINDOW w AS (ORDER BY created_at DESC,id DESC)
), sized AS (
    SELECT *,max(running_size) OVER () > $3::int AS overflow FROM ranked
), chosen AS (
    SELECT *, overflow AND running_size > ($3*2/3) AS compressed
    FROM sized
), sampled AS (
    SELECT *,sum(compressed::int) OVER (ORDER BY pos) AS older_position FROM chosen
), sized_excerpt AS (
    SELECT *, greatest(64,$3::bigint/greatest(1,count(*) FILTER (WHERE compressed) OVER ()))::int AS allowance
    FROM sampled WHERE NOT compressed OR older_position <= ($3/192)-1 OR pos=total
)
SELECT CASE WHEN compressed AND length(prompt)>allowance THEN left(prompt,allowance/2)||' […] '||right(prompt,allowance/2) ELSE prompt END AS prompt,
       CASE WHEN compressed AND length(answer)>allowance THEN left(answer,allowance/2)||' […] '||right(answer,allowance/2) ELSE answer END AS answer,
       total, full_size
FROM sized_excerpt JOIN conversation USING(id) ORDER BY pos
