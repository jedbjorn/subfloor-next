-- DevOps can answer the project role that escalated a box blocker.
ALTER TABLE role_messages
    DROP CONSTRAINT role_messages_check3,
    DROP CONSTRAINT role_messages_wake,
    ADD CONSTRAINT role_messages_ops_reply CHECK (
        from_role <> 'OPS' OR to_role = 'ADM'
        OR (kind IN ('info','done') AND to_role IN ('PLN','DEV','REV'))
    ),
    ADD CONSTRAINT role_messages_wake CHECK (
        wake = (kind IN ('request','escalation'))
        OR (wake AND kind='done' AND from_role='OPS' AND to_role IN ('ADM','PLN','DEV','REV'))
    );
