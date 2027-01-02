-- A single consistent snapshot. Never read or transmit document bodies here.
-- $3 is the server owner's name, $4 the parts, $5 an optional item.
-- $6 asks for the criteria, $7 searches them.
SELECT coalesce((SELECT jsonb_object_agg(key,value)
    FROM jsonb_each(jsonb_build_object(
 'streams',CASE WHEN $4 IS NULL OR 'streams'=ANY($4) THEN ARRAY(SELECT to_jsonb(s)||jsonb_build_object('number',n.number,
        'changed_by',credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$3))
    FROM streams s JOIN stream_numbers n ON n.stream_id=s.id WHERE s.project_id=$1 ORDER BY n.number) END,
 'features',CASE WHEN $4 IS NULL OR $4 && ARRAY['features','feature_refs','chat_features']::text[] THEN ARRAY(
    SELECT CASE WHEN 'feature_refs'=ANY($4) THEN jsonb_build_object(
       'id',f.id,'number',n.number,'title',f.title,'stream_id',f.stream_id,'status',f.status)
    WHEN 'chat_features'=ANY($4) THEN jsonb_build_object(
       'id',f.id,'number',n.number,'title',f.title,'stream_id',f.stream_id,'status',f.status,
       'summary',f.summary,'revision',f.revision,'has_criteria',f.criteria ~ '[^[:space:]]',
       'blockers',ARRAY(SELECT blocker_id FROM feature_blockers WHERE feature_id=f.id))
    ELSE (CASE WHEN $4 IS NULL OR $6 THEN to_jsonb(f) ELSE jsonb_build_object('id',f.id,'stream_id',f.stream_id,
        'title',f.title,'summary',f.summary,'status',f.status,'revision',f.revision,'updated_at',f.updated_at,
        'has_criteria',f.criteria ~ '[^[:space:]]', 'stamp',(/* card stamp */)::text) END)||jsonb_build_object(
    'number',n.number,
    'changed_by',credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$3),
    'changed_at',n.changed_at,
    -- Delivered and approved, and still open: part is left, the next release
    -- ships it unless it waits for something, or it is not verified.
    'delivered',CASE WHEN $4 IS NULL THEN (SELECT jsonb_strip_nulls(jsonb_build_object(
        'left',CASE WHEN k.state='left' THEN k.remaining END,'built',CASE WHEN k.state='built' THEN true END,
        'waits',CASE WHEN k.state='built' THEN card_waits(f.id,$2) END)) FROM open_cards k WHERE k.feature_id=f.id) END,
    'release',CASE WHEN $4 IS NULL THEN card_release(f.id) END,
    'blockers',ARRAY(SELECT blocker_id FROM feature_blockers WHERE feature_id=f.id),
    'decisions',ARRAY(SELECT decision_id FROM feature_decisions WHERE feature_id=f.id),
    'decision_refs',ARRAY(SELECT jsonb_build_object('id',d.id,'number',dn.number,'title',decision_title(d.body))
            ||CASE WHEN d.later THEN '{"later":true}' ELSE '{}' END::jsonb
        FROM feature_decisions fd JOIN decisions d ON d.id=fd.decision_id
        JOIN decision_numbers dn ON dn.decision_id=d.id
        WHERE fd.feature_id=f.id AND d.project_id=f.project_id AND d.status='active')) END
    FROM features f JOIN feature_numbers n ON n.feature_id=f.id
    WHERE f.project_id=$1 AND ($5::uuid IS NULL OR f.id=$5) ORDER BY f.updated_at DESC,f.id) END,
 'delivery',CASE WHEN 'delivery'=ANY($4) THEN ARRAY(
    SELECT item FROM (/* delivery */) rows(item) ORDER BY item->>'id') END,
 'criteria_matches',CASE WHEN 'criteria_matches'=ANY($4) THEN ARRAY(
    SELECT id FROM features WHERE project_id=$1
      AND strpos(lower(criteria COLLATE /* search collation */),lower($7 COLLATE /* search collation */))>0) END,
 'docs',CASE WHEN $4 IS NULL OR 'docs'=ANY($4) THEN ARRAY(SELECT to_jsonb(d) FROM (
    SELECT id,number,title,kind,feature_id,revision,updated_at,retired,frozen,
        credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$3) AS changed_by,
        EXISTS(SELECT FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id
            -- One document can have many imported tasks. Stop at the first
            -- match via legacy_target instead of hashing the entire ledger.
            WHERE l.kind='task' AND l.id=d.id AND i.undone_at IS NULL OFFSET 0) AS task_list
    FROM documents d
    JOIN document_numbers n ON n.document_id=d.id
    WHERE d.project_id=$1 AND ($5::uuid IS NULL OR d.id=$5) ORDER BY updated_at DESC,frozen,id) d) END,
 'doc_refs',CASE WHEN 'doc_refs'=ANY($4) THEN ARRAY(SELECT to_jsonb(d) FROM (
    SELECT d.id,n.number,d.title,d.kind,d.feature_id,d.revision,d.retired,d.frozen
    FROM documents d JOIN document_numbers n ON n.document_id=d.id
    WHERE d.project_id=$1 ORDER BY d.updated_at DESC,d.frozen,d.id) d) END,
 'flags',CASE WHEN $4 IS NULL OR $4 && ARRAY['flags','flag_refs']::text[] THEN ARRAY(
    SELECT (CASE WHEN 'flag_refs'=ANY($4) THEN jsonb_build_object(
        'id',t.id,'feature_id',t.feature_id,'stream_id',t.stream_id,'title',t.title,
        'resolved',t.resolved,'revision',t.revision,'updated_at',t.updated_at) ELSE to_jsonb(t) END)||jsonb_build_object('number',n.number,
        'changed_by',credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$3))
    FROM flags t JOIN flag_numbers n ON n.flag_id=t.id WHERE t.project_id=$1 AND ($5::uuid IS NULL OR t.id=$5) ORDER BY updated_at DESC,t.id) END,
 'runs',CASE WHEN $4 IS NULL OR 'runs'=ANY($4) THEN ARRAY(SELECT to_jsonb(r) FROM (
    SELECT recent.id,recent.feature_id,recent.conversation_id,recent.created_at,recent.kind,recent.status,
        w.work_ref,w.feature_ref
    FROM (
        SELECT r.id,r.feature_id,r.conversation_id,r.created_at,r.kind,r.status,r.job_parent
        FROM runs r JOIN conversations c ON r.conversation_id=c.id
        WHERE c.project_id=$1 AND c.owner_login=$2 AND r.feature_id IS NOT NULL AND r.sprint_run IS NULL
          AND ($5::uuid IS NULL OR r.feature_id=$5)
        ORDER BY r.created_at DESC,r.id LIMIT 500
    ) recent
    LEFT JOIN work_references w ON w.run_id=coalesce(work_of(recent.job_parent),recent.id)
        AND w.conversation_id=recent.conversation_id AND w.project_id=$1 AND w.owner_login=$2
    ORDER BY recent.created_at DESC,recent.id) r) END
    )) WHERE value <> 'null'::jsonb),'{}') FROM members WHERE project_id=$1 AND login=$2
