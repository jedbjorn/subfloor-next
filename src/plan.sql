-- A single consistent snapshot. Never read or transmit document bodies here.
-- $3 is the server owner's name. A name is null for a project's sole member.
SELECT jsonb_build_object(
 'streams',ARRAY(SELECT to_jsonb(s)||jsonb_build_object('number',n.number,
        'changed_by',credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$3))
    FROM streams s JOIN stream_numbers n ON n.stream_id=s.id WHERE s.project_id=$1 ORDER BY n.number),
 'features',ARRAY(SELECT to_jsonb(f)||jsonb_build_object(
    'number',n.number,
    'changed_by',credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$3),
    'changed_at',n.changed_at,
    -- Delivered and approved, and still open: part is left, the next release
    -- ships it unless it waits for something, or it is not verified.
    'delivered',(SELECT jsonb_strip_nulls(jsonb_build_object('left',CASE WHEN k.state='left' THEN k.remaining END,
            'built',CASE WHEN k.state='built' THEN true END,
            'waits',CASE WHEN k.state='built' THEN card_waits(f.id,$2) END))
        FROM open_cards k WHERE k.feature_id=f.id),
    'release',card_release(f.id),
    'blockers',ARRAY(SELECT blocker_id FROM feature_blockers WHERE feature_id=f.id),
    'decisions',ARRAY(SELECT decision_id FROM feature_decisions WHERE feature_id=f.id),
    'decision_refs',ARRAY(SELECT jsonb_build_object('id',d.id,'number',dn.number,'title',decision_title(d.body))
            ||CASE WHEN d.later THEN '{"later":true}' ELSE '{}' END::jsonb
        FROM feature_decisions fd JOIN decisions d ON d.id=fd.decision_id
        JOIN decision_numbers dn ON dn.decision_id=d.id
        WHERE fd.feature_id=f.id AND d.project_id=f.project_id AND d.status='active'))
    FROM features f JOIN feature_numbers n ON n.feature_id=f.id WHERE f.project_id=$1 ORDER BY f.updated_at DESC,f.id),
 'docs',ARRAY(SELECT to_jsonb(d) FROM (
    SELECT id,number,title,kind,feature_id,revision,updated_at,retired,frozen,
        credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$3) AS changed_by,
        EXISTS(SELECT FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id
            WHERE l.kind='task' AND l.id=d.id AND i.undone_at IS NULL) AS task_list
    FROM documents d
    JOIN document_numbers n ON n.document_id=d.id
    WHERE d.project_id=$1 ORDER BY updated_at DESC,frozen,id) d),
 'flags',ARRAY(SELECT to_jsonb(t)||jsonb_build_object('number',n.number,
        'changed_by',credit(n.changed_by,n.changed_via,(SELECT sole_member($1)),$3))
    FROM flags t JOIN flag_numbers n ON n.flag_id=t.id WHERE t.project_id=$1 ORDER BY updated_at DESC,t.id),
 'runs',ARRAY(SELECT to_jsonb(r) FROM (
    SELECT r.id,r.feature_id,r.conversation_id,r.created_at,r.kind,r.status,w.work_ref,w.feature_ref
    FROM runs r JOIN conversations c ON r.conversation_id=c.id
    LEFT JOIN work_references w ON w.run_id=coalesce(work_of(r.job_parent),r.id) AND w.conversation_id=c.id
        AND w.project_id=c.project_id AND w.owner_login=c.owner_login
    WHERE c.project_id=$1 AND c.owner_login=$2 AND r.feature_id IS NOT NULL AND r.sprint_run IS NULL
    ORDER BY r.created_at DESC LIMIT 500) r)
) FROM members WHERE project_id=$1 AND login=$2
