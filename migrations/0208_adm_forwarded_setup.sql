-- An ADM turn can act on the same operator's request forwarded from a
-- project's role or from their server DevOps chat.
CREATE FUNCTION adm_forwarded_word(turn uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(
        SELECT FROM runs r
        JOIN conversations adm ON adm.id=r.conversation_id AND adm.role='ADM'
        JOIN role_messages msg ON msg.id=r.role_message
        JOIN runs source ON source.id=msg.from_run
        JOIN conversations sender ON sender.id=source.conversation_id
        WHERE r.id=turn AND msg.to_role='ADM' AND msg.to_project=adm.project_id
          AND msg.kind IN ('request','escalation')
          AND msg.owner_login=adm.owner_login AND sender.owner_login=adm.owner_login
          AND msg.from_conversation=sender.id AND source.role_message IS NULL
          AND source.kind='ask' AND source.job_parent IS NULL AND source.release_news IS NULL
          AND NOT source.cancel_requested
          AND (sender.project_id=adm.project_id OR
               (sender.role='OPS' AND sender.project_id IS NULL AND adm.owner_login='local'))
          AND NOT EXISTS(SELECT FROM ops_requests q
                         WHERE q.run_id=source.id AND q.started_by<>'owner')
    )
$$;

CREATE OR REPLACE FUNCTION adm_setup_message(thread uuid, adm uuid, ops uuid) RETURNS uuid
LANGUAGE sql STABLE AS $$
    SELECT m.id FROM role_messages m JOIN runs r ON r.id=m.from_run
    WHERE m.thread_id=thread AND m.from_conversation=adm AND m.to_conversation=ops
      AND m.from_role='ADM' AND m.to_role='OPS' AND m.kind='escalation' AND m.wake
      AND r.conversation_id=adm AND r.setup_grant IS NOT NULL AND NOT r.cancel_requested
      AND (r.role_message IS NULL OR adm_forwarded_word(r.id))
    ORDER BY m.created_at,m.id LIMIT 1
$$;

CREATE OR REPLACE FUNCTION persons_word(turn uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT (c.role<>'ADM' OR r.role_message IS NULL OR adm_forwarded_word(r.id) OR EXISTS(
        SELECT FROM role_messages reply
        JOIN role_messages source ON source.id=adm_setup_message(reply.thread_id,c.id,reply.from_conversation)
        JOIN runs original ON original.id=source.from_run
        WHERE reply.id=r.role_message AND reply.wake AND reply.kind='done'
          AND reply.from_role='OPS' AND reply.to_role='ADM'
          AND reply.to_conversation=c.id AND r.setup_grant=original.setup_grant
    )) AND NOT EXISTS(SELECT FROM ops_requests q WHERE q.run_id=r.id AND q.started_by<>'owner')
    FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=turn
$$;
