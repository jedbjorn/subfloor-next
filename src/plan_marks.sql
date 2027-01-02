-- Mark exactly the lists the caller requested. Chat times and unlinked runs
-- are absent, as they do not appear in the plan.
SELECT jsonb_build_object(
 'streams',CASE WHEN 'streams'=ANY($3) THEN (
    SELECT md5(coalesce(string_agg(s.id::text||s.xmin::text||n.xmin::text,'' ORDER BY s.id),''))
    FROM streams s JOIN stream_numbers n ON n.stream_id=s.id WHERE s.project_id=$1) END,
 'features',CASE WHEN 'features'=ANY($3) THEN concat(
    (SELECT coalesce(bit_xor(/* card stamp */),0)
     FROM features f JOIN feature_numbers n ON n.feature_id=f.id WHERE f.project_id=$1), '/',
    md5(concat(
        (SELECT string_agg(b.feature_id::text||b.blocker_id::text,'' ORDER BY b.feature_id,b.blocker_id)
         FROM feature_blockers b JOIN features f ON f.id=b.feature_id WHERE f.project_id=$1), '|',
        (SELECT string_agg(l.feature_id::text||d.id::text||d.xmin::text,'' ORDER BY l.feature_id,d.id)
         FROM feature_decisions l JOIN features f ON f.id=l.feature_id
         JOIN decisions d ON d.id=l.decision_id AND d.project_id=f.project_id WHERE f.project_id=$1)
    ))) END,
 'chat_features',CASE WHEN 'chat_features'=ANY($3) THEN md5(concat(
    (SELECT string_agg(f.id::text||f.xmin::text||n.number::text,'' ORDER BY f.id)
     FROM features f JOIN feature_numbers n ON n.feature_id=f.id WHERE f.project_id=$1), '|',
    (SELECT string_agg(b.feature_id::text||b.blocker_id::text,'' ORDER BY b.feature_id,b.blocker_id)
     FROM feature_blockers b JOIN features f ON f.id=b.feature_id WHERE f.project_id=$1)
    )) END,
 'feature_refs',CASE WHEN 'feature_refs'=ANY($3) THEN (
    SELECT md5(coalesce(string_agg(jsonb_build_array(f.id,n.number,f.title,f.stream_id,f.status)::text,'' ORDER BY f.id),''))
    FROM features f JOIN feature_numbers n ON n.feature_id=f.id WHERE f.project_id=$1) END,
 'docs',CASE WHEN $3 && ARRAY['docs','doc_refs']::text[] THEN (
    SELECT md5(coalesce(string_agg(d.id::text||d.xmin::text||n.xmin::text,'' ORDER BY d.id),''))
    FROM documents d JOIN document_numbers n ON n.document_id=d.id WHERE d.project_id=$1) END,
 'flags',CASE WHEN $3 && ARRAY['flags','flag_refs']::text[] THEN (
    SELECT md5(coalesce(string_agg(t.id::text||t.xmin::text||n.xmin::text,'' ORDER BY t.id),''))
    FROM flags t JOIN flag_numbers n ON n.flag_id=t.id WHERE t.project_id=$1) END,
 'runs',CASE WHEN 'runs'=ANY($3) THEN (
    SELECT md5(coalesce(string_agg(rmark::text,'' ORDER BY rmark.created_at,rmark.id),''))
    FROM (SELECT r.id,r.status,r.feature_id,r.conversation_id,r.created_at,r.kind,r.job_parent
          FROM runs r JOIN conversations c ON c.id=r.conversation_id
          WHERE c.project_id=$1 AND c.owner_login=$2 AND r.feature_id IS NOT NULL AND r.sprint_run IS NULL
          ORDER BY r.created_at DESC,r.id LIMIT 500) rmark) END,
 'delivery',CASE WHEN 'delivery'=ANY($3) THEN (
    SELECT md5(coalesce(string_agg(item::text,'' ORDER BY item->>'id'),''))
    FROM (/* delivery */) rows(item)) END
) FROM members WHERE project_id=$1 AND login=$2
