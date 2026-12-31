SELECT jsonb_build_object(
    'id',j.id,'project_id',j.project_id,'source_run',j.source_run,
    'conversation_id',r.conversation_id,'label',j.label,'tree',j.tree,
    'timeout_seconds',j.timeout_seconds,'state',j.state,'exit_code',j.exit_code,
    'trouble',CASE WHEN j.state='running' THEN j.trouble END,
    'started_at',j.started_at,'created_at',j.created_at,'finished_at',j.finished_at,
    'cancel_requested',j.cancel_requested,'restarts',j.restarts,'expired',j.log IS NULL,
    'wake',coalesce(r.job_wake,'off'),'follow_up',f.id,'follow_up_status',f.status
) || CASE WHEN $5 THEN jsonb_build_object('log',j.log) ELSE '{}'::jsonb END
  || CASE WHEN w.run_id IS NULL THEN '{}'::jsonb ELSE
       jsonb_build_object('run_kind',r.kind,'work_ref',w.work_ref,'feature_ref',w.feature_ref) END
FROM background_jobs j JOIN members m ON m.login=j.owner_login AND m.project_id=j.project_id
LEFT JOIN runs r ON r.id=j.source_run LEFT JOIN runs f ON f.job_parent=j.source_run
-- Operator receipts only. Keep the agent's conversation-scoped job tool
-- free of assignment titles and prior request text.
LEFT JOIN work_references w ON $3::uuid IS NULL AND w.run_id=coalesce(work_of(r.job_parent),r.id)
    AND w.conversation_id=r.conversation_id AND w.project_id=j.project_id AND w.owner_login=j.owner_login
WHERE j.owner_login=$1 AND ($2::uuid IS NULL OR j.project_id=$2)
    AND ($3::uuid IS NULL OR r.conversation_id=$3) AND ($4::bigint IS NULL OR j.id=$4)
ORDER BY j.id DESC LIMIT 100
