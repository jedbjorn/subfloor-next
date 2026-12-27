-- A plain Start sprint from plan has a source turn but no launch_proposal.
-- Keep it separate so a plain start never supersedes a proposal in the chat.
CREATE TABLE plan_sprints (
    reply uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    sprint uuid NOT NULL UNIQUE REFERENCES runs ON DELETE CASCADE
);

-- A filing belongs only to its operator and that particular stop. A new
-- finish, even of the same run, is a different decision. Never update runs.
CREATE TABLE work_history (
    run_id uuid REFERENCES runs ON DELETE CASCADE,
    login text REFERENCES operators ON DELETE CASCADE,
    token text NOT NULL,
    PRIMARY KEY (run_id,login)
);

-- A corrected-spec launch records this link on the successor, which can
-- be outside the board page. No title, feature or prompt matching.
CREATE INDEX sprint_predecessor ON runs ((delivery#>>'{linked,run}'),created_at DESC,id DESC)
    WHERE kind='sprint' AND sprint_run IS NULL AND delivery#>>'{linked,run}' IS NOT NULL;

-- One rule for ranking stopped assignments before LIMIT, showing their
-- disposition on the board and in Review, and accepting a person's click.
-- Only a stopped failure or blocker without a live action gets a token.
CREATE FUNCTION board_stop(work uuid, project uuid, who text) RETURNS jsonb
LANGUAGE sql STABLE AS $$
    WITH stopped AS (
        SELECT r.id,CASE WHEN f.id IS NULL AND r.job_wake='skipped' AND r.status IN ('verified','complete')
                         THEN 'blocked' ELSE coalesce(f.status,r.status) END AS outcome,
            concat(coalesce(f.id,r.id), '/', coalesce(f.status,r.status), '/',
                extract(epoch FROM CASE WHEN f.id IS NULL THEN r.finished_at ELSE f.finished_at END)) AS version
        FROM runs r JOIN conversations c ON c.id=r.conversation_id
        LEFT JOIN runs f ON f.job_parent=r.id AND f.conversation_id=c.id
        WHERE r.id=work AND c.project_id=project AND c.owner_login=who
          AND r.kind IN ('sprint','build') AND r.sprint_run IS NULL AND r.job_parent IS NULL
          AND r.status NOT IN ('running','queued')
          AND (coalesce(f.status,r.status) IN ('cancelled','failed','blocked')
            OR (f.id IS NULL AND r.job_wake='skipped' AND r.status IN ('verified','complete')))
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
            -- Include any live background work and its one follow-up.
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
            FROM runs a JOIN conversations c ON c.id=a.conversation_id
            -- As in check_in and chat_actions, the legacy prompt and the
            -- reserve override apply only to the last turn of that chat.
            -- Open question records and undelivered answers are independent.
            CROSS JOIN LATERAL (SELECT NOT EXISTS(
                SELECT FROM runs n WHERE n.conversation_id=a.conversation_id
                  AND (n.created_at,n.id)>(a.created_at,a.id)) AS latest) turn
            WHERE (a.id=s.id OR a.job_parent=s.id OR a.sprint_run=s.id)
              AND c.project_id=project AND c.owner_login=who) requests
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

-- Keep the original finish line intact for Review. Older direct sprints
-- recorded an instruction to configure a check and retry, even after a
-- check was saved. A retry uses the launch settings, not today's target.
CREATE FUNCTION work_progress(kind text, status text, line text, project uuid) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN kind='sprint' AND status='blocked' AND
        (starts_with(line,'Configure a dev check and retry to verify the sprint.')
         OR starts_with(line,'No dev check ran for this sprint.'))
    THEN CASE WHEN EXISTS(SELECT FROM projects WHERE id=project AND btrim(verify)<>'')
         THEN 'A dev check is saved now. Request a fresh check on the preserved candidate in the current environment.'
         ELSE 'Save a dev check, then request a fresh check on the preserved candidate.' END
        || substr(line,strpos(line,'.')+1)
    ELSE line END
$$;
