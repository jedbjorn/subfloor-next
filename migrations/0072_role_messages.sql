-- Role-to-role messages (src/messages.rs). A role writes to another along a
-- fixed chain that the host enforces: PLN, DEV and REV to their project's
-- ADM; ADM to DevOps and back; DevOps to the ADM of any of its projects; ADM
-- to DEV only on the operator's own grant below. A request or an escalation
-- queues a turn in the receiver's chat; info and done wait for its next turn.
CREATE TABLE role_messages (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    thread_id uuid NOT NULL,
    -- The thread's first line, for the person: "ADM and DevOps went back and forth …".
    subject text NOT NULL CHECK (char_length(subject) BETWEEN 1 AND 120),
    -- Wake hops on this thread since the last turn a person started.
    hops integer NOT NULL CHECK (hops >= 1),
    -- The sender. DevOps has no project.
    from_project uuid REFERENCES projects ON DELETE CASCADE,
    from_role text NOT NULL CHECK (from_role IN ('PLN','DEV','REV','ADM','OPS')),
    from_seat integer CHECK (from_seat >= 1),
    from_conversation uuid NOT NULL REFERENCES conversations ON DELETE CASCADE,
    from_run uuid REFERENCES runs ON DELETE SET NULL,
    -- The receiver: a role in a project, or DevOps. Its chat is known for a
    -- reply, and otherwise settled when the message wakes or is read.
    to_project uuid REFERENCES projects ON DELETE CASCADE,
    to_role text NOT NULL CHECK (to_role IN ('PLN','DEV','REV','ADM','OPS')),
    to_seat integer CHECK (to_seat >= 1),
    to_conversation uuid REFERENCES conversations ON DELETE CASCADE,
    -- Whose chats the receiver side lives in.
    owner_login text NOT NULL REFERENCES operators,
    -- For the planner's sprint messages (later).
    sprint_run uuid REFERENCES runs ON DELETE SET NULL,
    kind text NOT NULL CHECK (kind IN ('request','escalation','info','done')),
    body text NOT NULL CHECK (octet_length(body) BETWEEN 1 AND 4096),
    -- A request or an escalation wakes the receiver unless held: 'hops' after
    -- six wake hops without a person, 'hourly' past the sender's ceiling,
    -- 'gone' when the receiver left the project.
    wake boolean NOT NULL,
    held text CHECK (held IN ('hops','hourly','gone')),
    woke_run uuid REFERENCES runs ON DELETE SET NULL,
    -- The receiver's turn that read a message that did not wake it.
    delivered_run uuid REFERENCES runs ON DELETE SET NULL,
    -- The person dismissed the thread's Check in line.
    set_aside boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (wake = (kind IN ('request','escalation'))),
    CHECK ((from_role = 'OPS') = (from_project IS NULL)),
    CHECK ((to_role = 'OPS') = (to_project IS NULL)),
    CHECK (from_role <> 'OPS' OR to_role = 'ADM')
);
CREATE INDEX role_messages_thread ON role_messages(thread_id, created_at);
CREATE INDEX role_messages_due ON role_messages(created_at)
    WHERE wake AND held IS NULL AND woke_run IS NULL;
CREATE INDEX role_messages_unread ON role_messages(to_project, to_role, owner_login)
    WHERE delivered_run IS NULL AND woke_run IS NULL;
CREATE INDEX role_messages_sender ON role_messages(from_conversation, created_at);
CREATE INDEX role_messages_run ON role_messages(from_run);

-- A turn a role's message woke. Ranked with sprint steps by the scheduler.
ALTER TABLE runs ADD COLUMN role_message uuid REFERENCES role_messages ON DELETE SET NULL;
CREATE UNIQUE INDEX runs_role_message ON runs(role_message);

-- The operator's own permission for ADM to write to DEV: a button in the ADM
-- chat or the exact command "allow adm dev". One message, within 30 minutes.
-- Nothing a model writes can create one.
CREATE TABLE message_grants (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    login text NOT NULL REFERENCES operators,
    via text NOT NULL CHECK (via IN ('button','chat')),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    used_by uuid REFERENCES role_messages ON DELETE SET NULL,
    used_at timestamptz
);
CREATE INDEX message_grants_live ON message_grants(project_id, login, expires_at) WHERE used_at IS NULL;

-- Who may read a message: each side belongs to the chats it lives in. A
-- project side needs the chat's owner still a member; the DevOps side is the
-- server owner's ('local', as in check_in).
CREATE FUNCTION role_message_visible(message uuid, reader text) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(
        SELECT FROM role_messages m JOIN conversations f ON f.id=m.from_conversation
        WHERE m.id=message AND (
            (m.from_role='OPS' AND reader='local' AND f.owner_login='local')
            OR (m.from_role<>'OPS' AND f.owner_login=reader
                AND EXISTS(SELECT FROM members x WHERE x.project_id=m.from_project AND x.login=reader))
            OR (m.to_role='OPS' AND reader='local' AND m.owner_login='local')
            OR (m.to_role<>'OPS' AND m.owner_login=reader
                AND EXISTS(SELECT FROM members x WHERE x.project_id=m.to_project AND x.login=reader))))
$$;

-- What a chat shows for one turn: the message that woke it, the messages it
-- read, and the ones it sent with their replies. Only what the reader may see.
CREATE FUNCTION role_message_items(turn uuid, reader text) RETURNS jsonb LANGUAGE sql STABLE AS $$
    WITH related AS (
        SELECT m.*,CASE WHEN m.id=(SELECT role_message FROM runs WHERE id=turn) THEN 'woke'
                        WHEN m.from_run=turn THEN 'sent' ELSE 'read' END AS place
        FROM role_messages m
        WHERE m.id=(SELECT role_message FROM runs WHERE id=turn) OR m.from_run=turn OR m.delivered_run=turn
    )
    SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object(
        'id',m.id,'thread_id',m.thread_id,'place',m.place,'kind',m.kind,'body',m.body,
        'from_role',m.from_role,'from_seat',m.from_seat,'to_role',m.to_role,'to_seat',m.to_seat,
        'from_project',fp.name,'to_project',tp.name,'held',m.held,'created_at',m.created_at,
        'woke',m.woke_run IS NOT NULL,'pending',m.wake AND m.held IS NULL AND m.woke_run IS NULL,
        'reply',CASE WHEN m.place='sent' THEN (
            SELECT jsonb_build_object('kind',r.kind,'body',r.body,'created_at',r.created_at,'from_role',r.from_role)
            FROM role_messages r WHERE r.thread_id=m.thread_id AND r.created_at>m.created_at
              AND r.from_role=m.to_role AND r.to_conversation=m.from_conversation
            ORDER BY r.created_at LIMIT 1) END
    )) ORDER BY m.place='sent',m.created_at)
    FROM related m LEFT JOIN projects fp ON fp.id=m.from_project LEFT JOIN projects tp ON tp.id=m.to_project
    WHERE role_message_visible(m.id, reader)
$$;
