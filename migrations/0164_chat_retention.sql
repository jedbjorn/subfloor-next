-- Only a turn brings a conversation under automatic retention. Reading an
-- old transcript on upgrade cannot tell us whether its results were seen.
ALTER TABLE conversations ADD COLUMN auto_close boolean NOT NULL DEFAULT false;
UPDATE conversations c SET auto_close=true WHERE c.closed_at IS NULL AND c.role<>'OPS'
  AND EXISTS(SELECT FROM runs r WHERE r.conversation_id=c.id AND r.status IN ('queued','running'));
CREATE INDEX chats_to_close ON conversations(id) WHERE auto_close AND closed_at IS NULL;

-- A new turn, including a job wake or a resumed step, always wins over a
-- previous close. Keep the existing runs_reopen_chat trigger on INSERT.
CREATE OR REPLACE FUNCTION reopen_chat() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE conversations SET closed_at=NULL,auto_close=(role<>'OPS')
    WHERE id=NEW.conversation_id AND (closed_at IS NOT NULL OR (role<>'OPS' AND NOT auto_close));
    RETURN NULL;
END $$;
CREATE TRIGGER resume_chat AFTER UPDATE OF status ON runs FOR EACH ROW
    WHEN (NEW.conversation_id IS NOT NULL AND NEW.status='queued' AND OLD.status<>'queued')
    EXECUTE FUNCTION reopen_chat();

-- An empty upload has a file on disk too. A committed deletion stays on
-- the cleanup list until the original and both derived copies are gone.
ALTER TABLE chat_files ADD COLUMN purged_at timestamptz;
CREATE INDEX chat_files_to_remove ON chat_files(id) WHERE deleted_at IS NOT NULL AND purged_at IS NULL;

-- The transcript is the owner of the files. A parallel unit can consume
-- its sprint's files and a host-launched mini can still have outstanding
-- work on its planner's card after the proposing turn finishes.
CREATE FUNCTION chat_in_use(chat uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    WITH direct AS MATERIALIZED (SELECT id FROM runs WHERE conversation_id=chat),
    work AS MATERIALIZED (
        SELECT id FROM direct
        UNION ALL SELECT id FROM runs WHERE sprint_run IN (SELECT id FROM direct)
        UNION ALL SELECT launched_run FROM launch_proposals
            WHERE run_id IN (SELECT id FROM direct) AND launched_run IS NOT NULL
    ), turns AS MATERIALIZED (
        SELECT id FROM work
        UNION ALL SELECT id FROM runs WHERE parent_run IN (SELECT id FROM work)
        UNION ALL SELECT id FROM runs WHERE mini_return IN (SELECT id FROM work)
    )
    SELECT EXISTS(SELECT FROM turns t JOIN runs r USING(id)
                  WHERE r.status IN ('queued','running') OR r.job_wake='pending'
                  OR (r.status='blocked' AND NOT r.cancel_requested AND
                     (r.resume_at IS NOT NULL OR r.delivery->>'stage' IN ('limited','escalated'))))
        OR EXISTS(SELECT FROM chat_actions WHERE conversation_id=chat AND detail='reserve')
        OR EXISTS(SELECT FROM run_inputs WHERE run_id IN (SELECT id FROM turns) AND status IN ('pending','sending'))
        OR EXISTS(SELECT FROM background_jobs WHERE source_run IN (SELECT id FROM turns)
                  AND state IN ('queued','running'))
        OR EXISTS(SELECT FROM subagent_activity WHERE work_id IN (SELECT id FROM turns) AND outstanding>0)
        OR EXISTS(SELECT FROM acceptance_checks WHERE run_id IN (SELECT id FROM turns)
                  AND status IN ('queued','running'))
        OR EXISTS(SELECT FROM box_leases WHERE run_id IN (SELECT id FROM turns))
        OR EXISTS(SELECT FROM question_answers WHERE conversation_id=chat AND delivered_at IS NULL)
        OR EXISTS(SELECT FROM role_messages WHERE wake AND woke_run IS NULL AND held IS NULL
                  AND (to_conversation=chat OR from_conversation=chat))
        OR EXISTS(SELECT FROM chat_compactions WHERE conversation_id=chat AND status IN ('queued','running'))
        OR EXISTS(SELECT FROM chat_closings WHERE conversation_id=chat AND status IN ('queued','running'))
$$;

-- Check every underlying action, unseen receipt and stage, even when a
-- higher-priority indicator hides it. Include the launcher's copy too.
CREATE FUNCTION chat_ready_to_close(chat uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT NOT chat_in_use(chat)
       AND NOT EXISTS(SELECT FROM chat_activity WHERE conversation_id=chat)
       AND NOT EXISTS(SELECT FROM questions WHERE conversation_id=chat AND status='open')
       AND NOT EXISTS(SELECT FROM role_messages WHERE held IN ('hourly','hops')
           AND delivered_run IS NULL AND NOT set_aside AND (to_conversation=chat OR from_conversation=chat))
       AND NOT EXISTS(SELECT FROM runs r JOIN launch_proposals p ON p.run_id=r.id
           -- A late answer may deliver its own result on the same launch.
           CROSS JOIN LATERAL (SELECT p.launched_run AS id
               UNION ALL SELECT id FROM runs WHERE mini_return=p.launched_run) linked
           JOIN chat_activity a ON a.run_id=linked.id AND a.launch_chat=chat
           WHERE r.conversation_id=chat AND p.launched_run IS NOT NULL)
$$;
