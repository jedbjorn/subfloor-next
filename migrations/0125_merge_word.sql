-- The grants that let a pull request merge now. What the project says about
-- its merges counts at that moment: where merging deploys, a word given for
-- a whole sprint no longer does, only the one on this pull request.
CREATE FUNCTION merge_word(p pull_requests) RETURNS SETOF merge_grants LANGUAGE sql STABLE AS $$
    SELECT g.* FROM merge_grants g
    WHERE g.revoked_at IS NULL AND g.project_id = p.project_id
      AND (g.pr_id = p.id OR (g.sprint_run_id = granting_sprint(p.run_id)
           AND NOT EXISTS (SELECT FROM projects j WHERE j.id = p.project_id AND j.merge_deploys)))
$$;

CREATE OR REPLACE FUNCTION merge_view(pr uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'grant', (SELECT jsonb_build_object('id', g.id, 'kind', g.kind, 'by', g.granted_by,
                    'by_owner', g.granted_by = c.owner_login, 'via', g.via, 'at', run_ms(g.granted_at))
                  FROM merge_grants g
                  WHERE g.id = m.grant_id OR (m.id IS NULL AND g.id IN (SELECT w.id FROM merge_word(p) w))
                  ORDER BY g.id = m.grant_id DESC, g.kind = 'pr' DESC, g.granted_at DESC LIMIT 1),
        'wait', CASE WHEN m.state IS DISTINCT FROM 'merged' THEN p.merge_wait END,
        'reason', CASE WHEN m.state IS DISTINCT FROM 'merged' THEN p.merge_reason END,
        'merge', CASE WHEN m.id IS NOT NULL THEN jsonb_build_object(
            'state', m.state, 'sha', m.merge_sha, 'at', run_ms(m.merged_at), 'by_host', m.by_host,
            'branch_deleted', m.branch_deleted, 'checkout', m.checkout, 'note', m.note,
            'integration', (SELECT jsonb_build_object('id', a.id, 'status', a.status)
                            FROM acceptance_checks a WHERE a.id = m.integration)) END)
    FROM pull_requests p LEFT JOIN merges m ON m.pull_request = p.id
    JOIN runs r ON r.id = p.run_id JOIN conversations c ON c.id = r.conversation_id
    WHERE p.id = pr
$$;
