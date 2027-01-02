-- A server DevOps turn has no project. Its checkout is still bound to that
-- exact running turn, just as a project DevOps checkout is bound to its grant.
CREATE OR REPLACE FUNCTION box_authorized(pid uuid, actor text, caller_role text,
    run uuid, release uuid, membership uuid, settings bigint, waiting boolean)
RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT (EXISTS(SELECT FROM members a WHERE a.project_id=pid AND a.login=actor
                AND (membership IS NULL OR a.grant_id=membership))
            AND (EXISTS(SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id
                    WHERE r.id=run AND c.project_id=pid AND c.owner_login=actor AND c.role=caller_role
                      AND c.role IN ('DEV','REV','PLN','ADM') AND r.kind IN ('ask','build','sprint')
                      AND (r.status='running' OR waiting AND r.status='queued') AND NOT r.cancel_requested)
                OR EXISTS(SELECT FROM releases v WHERE v.id=release AND v.project_id=pid AND v.login=actor
                    AND (v.status='running' OR waiting AND v.status='waiting') AND NOT v.cancel_requested)))
    OR (caller_role='OPS' AND EXISTS(
        SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN ops_requests q ON q.run_id=r.id
        WHERE r.id=run AND c.role='OPS' AND c.owner_login=actor AND c.project_id IS NOT DISTINCT FROM pid
          AND r.kind='ask' AND (r.status='running' OR waiting AND r.status='queued') AND NOT r.cancel_requested
          AND ((pid IS NULL AND actor='local' AND r.setup_grant IS NULL)
               OR EXISTS(SELECT FROM members m WHERE m.project_id=pid AND m.login=actor AND m.role='admin'
                         AND m.grant_id=r.setup_grant AND (membership IS NULL OR m.grant_id=membership)))))
$$;
