-- Only a committed PLN close can produce a private report. A documentation
-- draft may have changed since that transaction. Never pass off edits as PLN.
SELECT jsonb_build_object(
    'project',p.name,'pid',p.id,'title',spec.title,'spec',spec.body,'spec_revision',spec.revision,
    'work_number',w.number,'feature_id',r.feature_id,'feature_label',r.delivery->>'feature_label',
    'card',(SELECT jsonb_build_object('shipped',k.moved_from IS NOT NULL,'left',k.remaining)
        FROM delivery_cards k WHERE k.run_id=r.id),'spec_id',spec.id,'spec_number',sn.number,
    'doc_id',guide.id,'doc_number',gn.number,'doc_title',gn.original_title,
    'guide',CASE WHEN guide.revision=1 THEN guide.body END,
    'closed',to_char(r.finished_at AT TIME ZONE 'UTC','DD Mon YYYY · HH24:MI "UTC"'),
    'target',r.dev,'environment',r.environment_revision,
    'check_times',(SELECT jsonb_object_agg(ms::text,
            to_char(to_timestamp(ms::text::double precision / 1000) AT TIME ZONE 'UTC','DD Mon YYYY HH24:MI:SS.MS'))
        FROM jsonb_path_query(r.delivery,'$.rounds[*].checks[*].checked_ms') ms
        WHERE ms::text ~ '^[0-9]{1,14}$'),
    'outdated',p.machine_id<>r.machine_id OR p.environment_revision<>r.environment_revision,
    'later',EXISTS(SELECT FROM runs t WHERE r.worktree<>'' AND t.conversation_id=c.id
        AND (t.created_at,t.id)>(r.created_at,r.id) AND r.worktree=t.worktree AND t.kind IN ('sprint','build')),
    'updates',(SELECT count(*) FROM run_inputs WHERE run_id=r.id AND status='accepted'),
    'flags',(SELECT jsonb_object_agg(f.id,jsonb_build_object(
            'resolved',f.resolved,'number',n.number,'title',n.original_title))
        FROM delivery_flags df JOIN flags f ON df.flag_id=f.id
        LEFT JOIN flag_numbers n ON n.project_id=p.id AND n.flag_id=f.id
        WHERE df.run_id=r.id AND f.project_id=p.id),
    'status',r.status,'cancel_requested',r.cancel_requested,'job_wake',r.job_wake,
    'timing',run_clock(r) || jsonb_build_object('waits',operator_waits(r.id,r.conversation_id)),
    'delivery',jsonb_build_object(
        'stage','concluded','agreed',r.delivery->'agreed',
        -- A mini-sprint's plan is JSON null: its planner only concludes.
        'planner',CASE WHEN r.delivery->>'agreed'='true' THEN r.delivery->'planner' ELSE r.delivery#>'{plan,planner}' END,
        'plan',CASE WHEN jsonb_typeof(r.delivery->'plan')='object' THEN (r.delivery->'plan')-'spec'-'reason' END,
        'conclusion',r.delivery->'conclusion',
        'live_drive',CASE WHEN r.delivery->>'live_drive' IS NOT NULL THEN true END,
        'repairs',r.delivery->'repairs',
        'units',r.delivery->'units','max_units',r.delivery->'max_units',
        -- Units with runs of their own: what REV approved in each. `flow` marks
        -- a sprint with one branch, whose rounds here are about the whole.
        'flow',r.delivery->'flow','linked',r.delivery#>'{linked,number}','kept',r.delivery#>'{linked,units}',
        'parts',CASE WHEN r.delivery->>'parallel'='true' OR r.delivery->>'branch' IS NOT NULL THEN (
            SELECT jsonb_agg(jsonb_build_object('unit',i.unit,'title',i.title,'kind',i.kind,'task',i.task,
                'requires',i.requires,'summary',i.summary,'left_out',i.skipped,'number',q.number,'repository',q.repository,
                'rounds',jsonb_array_length(u.delivery->'rounds'),'last',u.delivery#>'{rounds,-1}',
                'liberties',u.delivery->'liberties',
                -- On one branch the sprint lists them all.
                'yolo',CASE WHEN u.delivery#>>'{part,local}' IS DISTINCT FROM 'true' THEN u.delivery->'yolo' END) ORDER BY i.position)
            FROM work_items i LEFT JOIN runs u ON u.id=i.unit_run LEFT JOIN pull_requests q ON q.run_id=u.id
            WHERE i.run_id=r.id) END,
        'rounds',r.delivery->'rounds','yolo',r.delivery->'yolo','liberties',r.delivery->'liberties'))
FROM runs r JOIN conversations c ON r.conversation_id=c.id
JOIN projects p ON p.id=c.project_id
JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
LEFT JOIN work_labels w ON w.project_id=p.id AND w.owner_login=c.owner_login
    AND w.conversation_id=c.id AND w.run_id=r.id
JOIN delivery_documents d ON d.run_id=r.id
JOIN documents spec ON spec.id=d.spec_id AND spec.project_id=p.id AND spec.frozen
JOIN documents guide ON guide.id=d.doc_id AND guide.project_id=p.id
LEFT JOIN document_numbers sn ON sn.project_id=p.id AND sn.document_id=spec.id
LEFT JOIN document_numbers gn ON gn.project_id=p.id AND gn.document_id=guide.id
WHERE r.id=$1 AND c.owner_login=$2 AND r.status='verified'
  AND r.finished_at IS NOT NULL AND NOT r.cancel_requested AND NOT r.interrupted
  AND (r.delivery->>'parallel'='true' OR (named_checks_sound(r.named_checks,r.delivery#>'{rounds,-1}')
  AND (r.named_checks='[]' OR r.review_fingerprint=reviewed_version(r)
      OR (r.review_fingerprint IS NULL AND r.diff=''))))
  AND r.delivery->>'stage'='concluded'
  -- The frozen spec is the one the work was built to: PLN's plan for a sprint.
  -- A mini-sprint's was agreed before launch, unless PLN corrected it since.
  AND CASE r.kind
      WHEN 'sprint' THEN r.delivery#>>'{plan,feasible}'='true' AND r.delivery#>>'{plan,spec}'=spec.body
      WHEN 'build' THEN r.delivery->>'agreed'='true'
          AND spec.body=coalesce(r.delivery#>>'{respecs,-1,spec}',r.prompt)
  END
  AND r.delivery#>>'{conclusion,spec_id}'=d.spec_id::text
  AND r.delivery#>>'{conclusion,doc_id}'=d.doc_id::text
