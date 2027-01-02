-- Each branch matches the predicate of its live-grant index. A project
-- that deploys on merge still requires a direct word for the pull request.
CREATE OR REPLACE FUNCTION merge_word(p pull_requests) RETURNS SETOF merge_grants
LANGUAGE sql STABLE AS $$
    SELECT g.* FROM merge_grants g
    WHERE g.kind='pr' AND g.revoked_at IS NULL AND g.project_id=p.project_id AND g.pr_id=p.id
    UNION ALL
    SELECT g.* FROM (SELECT granting_sprint(p.run_id) AS id OFFSET 0) s
    JOIN merge_grants g ON g.sprint_run_id=s.id
    WHERE g.kind='sprint' AND g.revoked_at IS NULL AND g.project_id=p.project_id
      AND NOT EXISTS(SELECT FROM projects j WHERE j.id=p.project_id AND j.merge_deploys)
$$;

-- A recorded merge keeps its original grant after revocation.
CREATE OR REPLACE FUNCTION merge_view(pr uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'grant', (SELECT jsonb_build_object('id', g.id, 'kind', g.kind, 'by', g.granted_by,
                    'by_owner', g.granted_by = c.owner_login, 'via', g.via, 'at', run_ms(g.granted_at))
                  FROM (
                      SELECT g.* FROM merge_grants g WHERE g.id = m.grant_id
                      UNION ALL
                      SELECT w.* FROM merge_word(p) w WHERE m.id IS NULL
                  ) g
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

-- The job-parent key admits at most one child per turn. Find the end
-- directly, without sorting the chain to produce ordinal positions.
CREATE OR REPLACE FUNCTION last_follow_up(run uuid) RETURNS uuid LANGUAGE sql STABLE STRICT AS $$
    WITH RECURSIVE down AS (
        SELECT id FROM runs WHERE job_parent=run
        UNION ALL SELECT r.id FROM down JOIN runs r ON r.job_parent=down.id
    )
    SELECT d.id FROM down d WHERE NOT EXISTS(SELECT FROM runs r WHERE r.job_parent=d.id)
$$;

-- Find the related turns by their keys before checking what they wait for.
CREATE OR REPLACE FUNCTION board_stop(work uuid, project uuid, who text) RETURNS jsonb
LANGUAGE sql STABLE AS $$
    WITH stopped AS (
        SELECT r.id,CASE WHEN coalesce(f.job_wake,r.job_wake)='skipped' AND coalesce(f.status,r.status) IN ('verified','complete')
                         THEN 'blocked' ELSE coalesce(f.status,r.status) END AS outcome,
            concat(coalesce(f.id,r.id), '/', coalesce(f.status,r.status), '/',
                extract(epoch FROM CASE WHEN f.id IS NULL THEN r.finished_at ELSE f.finished_at END)) AS version
        FROM runs r JOIN conversations c ON c.id=r.conversation_id
        LEFT JOIN runs f ON f.id=last_follow_up(r.id) AND f.conversation_id=c.id
        WHERE r.id=work AND c.project_id=project AND c.owner_login=who
          AND r.kind IN ('sprint','build') AND r.sprint_run IS NULL AND r.job_parent IS NULL
          AND r.status NOT IN ('running','queued')
          AND (coalesce(f.status,r.status) IN ('cancelled','failed','blocked')
            OR (coalesce(f.job_wake,r.job_wake)='skipped' AND coalesce(f.status,r.status) IN ('verified','complete')))
    ), checked AS MATERIALIZED (
        SELECT s.*,(
            SELECT jsonb_build_object('id',n.id,'number',w.number,'conversation_id',n.conversation_id)
            FROM runs n JOIN work_labels w ON w.run_id=n.id
            JOIN conversations c ON c.id=n.conversation_id
            WHERE n.kind='sprint' AND n.sprint_run IS NULL AND n.delivery#>>'{linked,run}'=s.id::text
              AND c.project_id=project AND c.owner_login=who
              AND w.project_id=project AND w.owner_login=who AND w.number IS NOT NULL
            ORDER BY n.created_at DESC,n.id DESC LIMIT 1
        ) AS successor,(
            -- A question can outlive its turn and remain open in a unit.
            -- Include any live background work and its follow-ups.
            SELECT jsonb_build_object('reason',reason,'chat',chat)
            FROM (SELECT a.conversation_id AS chat,CASE
              WHEN (a.question IS NOT NULL AND NOT a.question_set_aside AND turn.latest)
                OR EXISTS(SELECT FROM questions q WHERE q.run_id=a.id AND q.status='open')
                OR EXISTS(SELECT FROM run_questions q WHERE q.run_id=a.id AND q.closed_at IS NULL)
                THEN 'question'
              WHEN EXISTS(SELECT FROM question_answers q WHERE q.asked_run=a.id AND q.delivered_at IS NULL)
                THEN 'answer'
              WHEN a.status IN ('queued','running') OR a.job_wake='pending'
                OR EXISTS(SELECT FROM background_jobs j WHERE j.source_run=a.id AND j.state IN ('queued','running'))
                THEN 'working'
              WHEN a.status='blocked' AND (a.on_hold OR a.resume_at IS NOT NULL
                OR (a.reserve_held AND NOT a.cancel_requested AND a.question IS NULL AND turn.latest)
                OR a.delivery->>'stage' IN ('limited','escalated','continuing')) THEN 'paused'
              WHEN EXISTS(SELECT FROM pull_requests p WHERE p.run_id=a.id AND p.state='open'
                    AND (p.approved_tree IS NOT NULL OR NOT p.draft)) THEN 'merge'
            END AS reason
            FROM LATERAL (
                SELECT s.id
                UNION SELECT follow_ups(s.id)
                UNION SELECT u.id FROM runs u WHERE u.sprint_run=s.id
            ) ids
            CROSS JOIN LATERAL (SELECT r.* FROM runs r WHERE r.id=ids.id OFFSET 0) a
            JOIN conversations c ON c.id=a.conversation_id
            -- As in check_in and chat_actions, the legacy prompt and the
            -- reserve override apply only to the last turn of that chat.
            -- Open question records and undelivered answers are independent.
            CROSS JOIN LATERAL (SELECT NOT EXISTS(
                SELECT FROM runs n WHERE n.conversation_id=a.conversation_id
                  AND (n.created_at,n.id)>(a.created_at,a.id)) AS latest) turn
            WHERE c.project_id=project AND c.owner_login=who) requests
            WHERE reason IS NOT NULL
            ORDER BY reason='question' DESC,reason,chat LIMIT 1
        ) AS pending
        FROM stopped s
    )
    SELECT jsonb_strip_nulls(jsonb_build_object('root',s.id,
        'history',s.pending IS NULL AND (s.outcome='cancelled' OR s.successor IS NOT NULL OR h.token IS NOT NULL),
        'request',s.pending->>'reason','replaced_by',s.successor,
        'question_chat',CASE WHEN s.pending->>'reason'='question' THEN s.pending->>'chat' END,
        'token',CASE WHEN s.pending IS NULL AND s.outcome IN ('failed','blocked')
            AND s.successor IS NULL THEN s.version END))
    FROM checked s LEFT JOIN work_history h ON h.run_id=s.id AND h.login=who AND h.token=s.version
$$;

-- The closing worker shares this view expansion across a round. A selected
-- chat still gets the scalar readiness check before its files are removed.
CREATE FUNCTION chat_close_candidates() RETURNS SETOF uuid LANGUAGE sql STABLE AS $$
    WITH activity AS MATERIALIZED (SELECT conversation_id,run_id,launch_chat FROM chat_activity),
    eligible AS MATERIALIZED (
        SELECT c.id FROM conversations c
        WHERE c.auto_close AND c.closed_at IS NULL
          AND NOT EXISTS(SELECT FROM activity a WHERE a.conversation_id=c.id)
          AND NOT EXISTS(SELECT FROM questions q WHERE q.conversation_id=c.id AND q.status='open')
          AND NOT EXISTS(SELECT FROM role_messages m WHERE m.held IN ('hourly','hops','failed')
              AND m.delivered_run IS NULL AND NOT m.set_aside AND (m.to_conversation=c.id OR m.from_conversation=c.id))
          AND NOT EXISTS(
              SELECT FROM activity a JOIN runs actual ON actual.id=a.run_id
              JOIN launch_proposals p ON p.launched_run=coalesce(actual.mini_return,actual.id)
              JOIN runs origin ON origin.id=p.run_id
              WHERE a.launch_chat=c.id AND origin.conversation_id=c.id)
    )
    SELECT id FROM eligible WHERE NOT chat_in_use(id) ORDER BY id LIMIT 32
$$;

CREATE INDEX runs_finished_usage ON runs(finished_at DESC) WHERE finished_at IS NOT NULL;

-- The unique (project_id, branch) index already supports project equality.
DROP INDEX pull_requests_project;
