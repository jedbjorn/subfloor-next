-- A DevOps completion can return to the ADM setup that asked for it.
ALTER TABLE role_messages DROP CONSTRAINT role_messages_check;
ALTER TABLE role_messages ADD CONSTRAINT role_messages_wake CHECK (
    wake = (kind IN ('request','escalation')) OR
    (wake AND kind='done' AND from_role='OPS' AND to_role='ADM')
);

CREATE FUNCTION adm_setup_message(thread uuid, adm uuid, ops uuid) RETURNS uuid
LANGUAGE sql STABLE AS $$
    SELECT m.id FROM role_messages m JOIN runs r ON r.id=m.from_run
    WHERE m.thread_id=thread AND m.from_conversation=adm AND m.to_conversation=ops
      AND m.from_role='ADM' AND m.to_role='OPS' AND m.kind='escalation' AND m.wake
      AND r.conversation_id=adm AND r.setup_grant IS NOT NULL AND r.role_message IS NULL
      AND NOT r.cancel_requested
    ORDER BY m.created_at,m.id LIMIT 1
$$;

CREATE OR REPLACE FUNCTION persons_word(turn uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT (c.role<>'ADM' OR r.role_message IS NULL OR EXISTS(
        SELECT FROM role_messages reply
        JOIN role_messages source ON source.id=adm_setup_message(reply.thread_id,c.id,reply.from_conversation)
        JOIN runs original ON original.id=source.from_run
        WHERE reply.id=r.role_message AND reply.wake AND reply.kind='done'
          AND reply.from_role='OPS' AND reply.to_role='ADM'
          AND reply.to_conversation=c.id AND r.setup_grant=original.setup_grant
    )) AND NOT EXISTS(SELECT FROM ops_requests q WHERE q.run_id=r.id AND q.started_by<>'owner')
    FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=turn
$$;
