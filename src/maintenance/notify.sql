-- Claims are durable before transmission. The event identity for a terminal
-- run and a later explicit release decision can never coincide.
INSERT INTO maintenance_notifications(event_id,run_id,revision,kind)
SELECT coalesce($3,r.id),r.id,s.notify_revision,
    CASE WHEN $3::uuid IS NOT NULL THEN 'deployment'
         WHEN r.status='verified' AND (r.delivery->>'bot_pr' IS NULL OR pr.ready)
         THEN 'integration' ELSE 'blocked' END
FROM maintenance_attempts a
JOIN maintenance_projects s ON s.project_id=a.project_id AND s.policy=a.policy
JOIN projects p ON p.id=s.project_id
JOIN members m ON m.project_id=p.id AND m.login='local' AND m.role='admin'
JOIN runs r ON r.id=a.run_id
LEFT JOIN maintenance_pr_reviews pr ON pr.run_id=r.id
JOIN conversations c ON c.id=r.conversation_id AND c.project_id=p.id AND c.owner_login='local'
WHERE a.run_id=$1 AND a.notify_revision=s.notify_revision AND s.notify_pin=$2
  AND s.mode IN ('prepare','drive') AND r.kind='build' AND r.delivery->>'maintenance_base' IS NOT NULL
  AND NOT r.cancel_requested AND NOT r.interrupted
  AND (
    ($3 IS NULL AND r.finished_at>statement_timestamp()-interval '90 seconds'
        AND EXISTS (SELECT FROM current_maintenance e WHERE e.run_id=r.id)
        AND p.machine_id=r.machine_id AND p.dev=r.dev AND p.verify=r.verify
        AND p.environment_revision=r.environment_revision
        AND NOT EXISTS (SELECT FROM decisions d WHERE d.id=ANY(r.session_decisions) AND d.status<>'active')
        AND (r.status IN ('blocked','failed') OR (r.status='verified' AND git_handoff(r,p.id,true))))
    OR
    ($3 IS NOT NULL AND r.status='verified' AND git_handoff(r,p.id,true)
        AND EXISTS (SELECT FROM maintenance_deployment_signals d
            WHERE d.run_id=r.id AND d.decision_id=$3
              AND d.confirmed_at BETWEEN statement_timestamp()-interval '90 seconds' AND statement_timestamp()))
  )
ON CONFLICT DO NOTHING RETURNING kind
