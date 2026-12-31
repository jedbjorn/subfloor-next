-- Every loop has a way out, and every job's result reaches its chat.

-- What old turns were not told stays history.
UPDATE background_jobs SET result_read=true WHERE state NOT IN ('queued','running') AND NOT result_read
    AND source_run IN (SELECT id FROM runs WHERE job_wake<>'pending' AND status NOT IN ('queued','running'));

-- The turns whose jobs can wake their chat, and the chat's last turn, whose
-- end decides whether it is waiting for that. A newer turn of the chat, or a
-- lost or cancelled job, no longer keeps back the other results.
-- `work` is the turn it goes on from: a message of another role is an Ask
-- between, not the chat's own work.
CREATE OR REPLACE VIEW eligible_job_follow_ups AS
    SELECT r.id,work.machine_id,c.project_id,work.id AS work,last.id AS last
    FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
    JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
    CROSS JOIN LATERAL (SELECT * FROM runs WHERE conversation_id=c.id AND live_drive IS NULL AND parent_run IS NULL
        ORDER BY created_at DESC,id DESC LIMIT 1) last
    CROSS JOIN LATERAL (SELECT * FROM runs WHERE conversation_id=c.id AND live_drive IS NULL AND parent_run IS NULL
        AND role_message IS NULL ORDER BY created_at DESC,id DESC LIMIT 1) work
    WHERE r.job_wake='pending' AND r.job_follow_up AND NOT r.cancel_requested
      AND NOT last.cancel_requested AND last.answer<>'' AND last.resume_at IS NULL
      -- A follow-up that failed is not started again: the next turn has the results.
      AND (last.status IN ('verified','complete') OR last.status='failed' AND last.job_parent IS NULL)
      AND p.machine_id=work.machine_id AND p.environment_revision=work.environment_revision
      AND (work.kind<>'sprint' OR work.delivery IS NOT NULL OR p.mode<>'solo')
      -- One a person cancelled is told with the next turn, and wakes nobody.
      AND EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id AND NOT j.cancel_requested
          AND (j.state IN ('queued','running') OR (j.state<>'cancelled' AND NOT j.result_read)));

-- A job that a follow-up starts brings its result back too, so follow-ups
-- form a chain. A failed one ends it (above), and so does a person's stop.
ALTER TABLE runs DROP CONSTRAINT no_automatic_wake_loop;

-- The assignment at the start of the chain, which has the name and number.
CREATE FUNCTION work_of(run uuid) RETURNS uuid LANGUAGE sql STABLE STRICT AS $$
    WITH RECURSIVE up AS (
        SELECT id,job_parent FROM runs WHERE id=run
        UNION ALL SELECT r.id,r.job_parent FROM up JOIN runs r ON r.id=up.job_parent
    ) SELECT id FROM up WHERE job_parent IS NULL
$$;

-- The chain of follow-ups after a turn, oldest first, and its newest one.
CREATE FUNCTION follow_ups(run uuid) RETURNS SETOF uuid LANGUAGE sql STABLE STRICT AS $$
    WITH RECURSIVE down AS (
        SELECT id,1 AS n FROM runs WHERE job_parent=run
        UNION ALL SELECT r.id,n+1 FROM down JOIN runs r ON r.job_parent=down.id
    ) SELECT id FROM down ORDER BY n
$$;
CREATE FUNCTION last_follow_up(run uuid) RETURNS uuid LANGUAGE sql STABLE STRICT AS $$
    SELECT id FROM follow_ups(run) WITH ORDINALITY AS f(id,n) ORDER BY n DESC LIMIT 1
$$;

-- As in 0165, with the newest follow-up instead of the first.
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
            FROM runs a JOIN conversations c ON c.id=a.conversation_id
            -- As in check_in and chat_actions, the legacy prompt and the
            -- reserve override apply only to the last turn of that chat.
            -- Open question records and undelivered answers are independent.
            CROSS JOIN LATERAL (SELECT NOT EXISTS(
                SELECT FROM runs n WHERE n.conversation_id=a.conversation_id
                  AND (n.created_at,n.id)>(a.created_at,a.id)) AS latest) turn
            WHERE (a.id=s.id OR a.id IN (SELECT follow_ups(s.id)) OR a.sprint_run=s.id)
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

-- As releases have them (`resume::later`): how often it was tried and when
-- it is again.
ALTER TABLE role_messages
    ADD COLUMN tries integer NOT NULL DEFAULT 0,
    ADD COLUMN retry_at timestamptz,
    DROP CONSTRAINT role_messages_held_check,
    -- 'failed': the receiver could not be woken. It reads it at its next turn.
    ADD CONSTRAINT role_messages_held_check CHECK (held IN ('hops','hourly','gone','failed'));
ALTER TABLE question_answers ADD COLUMN tries integer NOT NULL DEFAULT 0;

-- As runs have it: crashes in a row (`next_crash`).
ALTER TABLE chat_closings ADD COLUMN crashes integer NOT NULL DEFAULT 0;

-- As in 0164, with what could not wake its receiver.
CREATE OR REPLACE FUNCTION chat_ready_to_close(chat uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT NOT chat_in_use(chat)
       AND NOT EXISTS(SELECT FROM chat_activity WHERE conversation_id=chat)
       AND NOT EXISTS(SELECT FROM questions WHERE conversation_id=chat AND status='open')
       AND NOT EXISTS(SELECT FROM role_messages WHERE held IN ('hourly','hops','failed')
           AND delivered_run IS NULL AND NOT set_aside AND (to_conversation=chat OR from_conversation=chat))
       AND NOT EXISTS(SELECT FROM runs r JOIN launch_proposals p ON p.run_id=r.id
           -- A late answer may deliver its own result on the same launch.
           CROSS JOIN LATERAL (SELECT p.launched_run AS id
               UNION ALL SELECT id FROM runs WHERE mini_return=p.launched_run) linked
           JOIN chat_activity a ON a.run_id=linked.id AND a.launch_chat=chat
           WHERE r.conversation_id=chat AND p.launched_run IS NOT NULL)
$$;

-- A request that a machine refused waits longer each time the reason is the
-- same. `cause` is that reason when the machine was at fault and has been
-- repaired since; without one the machine lacks `tool`. A repair makes a new
-- revision, so a row with a cause has revision -1: `box_matches` keeps its
-- own rule for missing tools, and the turn below waits for the cause.
ALTER TABLE box_capability_gaps
    ADD COLUMN tries integer NOT NULL DEFAULT 1,
    ADD COLUMN cause text;

-- As in 0149, without who waits after a refusal. Others go first meanwhile. A
-- new image ends the wait.
CREATE OR REPLACE VIEW box_turns AS
    SELECT m.*,row_number() OVER (PARTITION BY m.machine_id ORDER BY
        EXISTS(SELECT FROM box_queue previous
            JOIN box_matches waiting ON waiting.machine_id=previous.last_machine
            JOIN box_queue other ON other.id=waiting.queue_id
            WHERE previous.last_machine=m.machine_id AND previous.project_id=q.project_id
              AND previous.status='finished' AND other.project_id<>q.project_id
              AND other.created_at<=previous.finished_at AND other.created_at<q.created_at),
        q.lane,q.created_at,q.id) AS position
    FROM box_matches m JOIN box_queue q ON q.id=m.queue_id
    WHERE box_authorized(q.project_id,q.login,q.role,q.run_id,q.release_id,q.grant_id,q.environment_revision,false)
      AND NOT EXISTS(SELECT FROM box_capability_gaps g
          WHERE g.queue_id=m.queue_id AND g.machine_id=m.machine_id
            AND g.cause IS NOT NULL AND g.recheck_at>statement_timestamp()
            AND (m.image IS NULL OR g.image_id IS NOT DISTINCT FROM (SELECT i.id FROM box_images i
                WHERE i.machine_id=m.machine_id AND i.kind=m.image AND i.state='current'
                  AND (m.image='fresh' OR i.project_id=q.project_id))));

-- As in 0154: what a machine lacks, not what it was refused for.
CREATE OR REPLACE VIEW box_capability_blocks AS
    SELECT DISTINCT g.machine_id,g.tool
    FROM box_queue q JOIN box_capability_gaps g ON g.queue_id=q.id AND g.machine_id=q.last_machine
    JOIN box_pool p ON p.machine_id=g.machine_id
    WHERE q.status='blocked' AND g.cause IS NULL AND p.live AND NOT p.paused AND p.state='idle'
      AND NOT EXISTS(SELECT FROM box_matches m WHERE m.queue_id=q.id);
