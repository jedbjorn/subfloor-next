-- DevOps acts by itself on what can be undone, a project admin has a DevOps
-- of their own project, and the owner approves a machine's connection in the
-- app (src/ops.rs, src/environments/duty.rs, src/environments/trust.rs).

-- What started a DevOps turn. Only the owner's own request reaches what
-- cannot be undone.
ALTER TABLE ops_requests
    ADD COLUMN started_by text NOT NULL DEFAULT 'owner'
        CHECK (started_by IN ('owner','message','box','request')),
    -- The test box a clean-up turn is for.
    ADD COLUMN machine_id uuid;
UPDATE ops_requests q SET started_by='message' FROM runs r
WHERE r.id=q.run_id AND r.role_message IS NOT NULL;
CREATE INDEX ops_requests_cause ON ops_requests(started_by, machine_id) WHERE started_by IN ('box','request');

-- The revision of a machine request DevOps was started for.
ALTER TABLE machine_requests ADD COLUMN devops_revision bigint;

-- DevOps of one project, for one of its admins. The server owner has the
-- server's own, which has no project.
ALTER TABLE conversations
    DROP CONSTRAINT conversation_scope,
    ADD CONSTRAINT conversation_scope CHECK (
        (project_id IS NOT NULL AND role IN ('DEV','ADM','PLN','REV'))
        OR (project_id IS NOT NULL AND role='OPS' AND owner_login<>'local')
        OR (project_id IS NULL AND role='OPS' AND owner_login='local')
    );

-- Its messages name the project. Only DevOps can be without one.
ALTER TABLE role_messages
    DROP CONSTRAINT role_messages_check1,
    DROP CONSTRAINT role_messages_check2,
    ADD CONSTRAINT role_messages_from CHECK (from_role='OPS' OR from_project IS NOT NULL),
    ADD CONSTRAINT role_messages_to CHECK (to_role='OPS' OR to_project IS NOT NULL);

CREATE OR REPLACE FUNCTION role_message_visible(message uuid, reader text) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(
        SELECT FROM role_messages m JOIN conversations f ON f.id=m.from_conversation
        WHERE m.id=message AND (
            (m.from_project IS NULL AND reader='local' AND f.owner_login='local')
            OR (m.from_project IS NOT NULL AND f.owner_login=reader
                AND EXISTS(SELECT FROM members x WHERE x.project_id=m.from_project AND x.login=reader))
            OR (m.to_project IS NULL AND reader='local' AND m.owner_login='local')
            OR (m.to_project IS NOT NULL AND m.owner_login=reader
                AND EXISTS(SELECT FROM members x WHERE x.project_id=m.to_project AND x.login=reader))))
$$;

-- What another admin's ADM wrote and no turn has read yet goes to that
-- admin's own DevOps, not to the server owner's. A plain member has none:
-- theirs stays with the server's.
UPDATE role_messages m SET to_project=m.from_project,to_conversation=NULL,owner_login=c.owner_login
FROM conversations c
WHERE c.id=m.from_conversation AND c.owner_login<>'local' AND m.to_role='OPS'
  AND m.woke_run IS NULL AND m.delivered_run IS NULL
  AND EXISTS(SELECT FROM members a WHERE a.project_id=m.from_project AND a.login=c.owner_login AND a.role='admin');

-- A machine's connection as DevOps proposed it. Only the owner's own tap
-- approves it, for exactly what it showed. The host then writes the private
-- entry its SSH client reads; this row alone gives access to nothing.
CREATE TABLE trusted_devices (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name text NOT NULL,
    platform text NOT NULL CHECK (platform IN ('linux','windows','macos')),
    address text NOT NULL,
    account text NOT NULL,
    -- Read by the host over the tailnet. Public.
    host_key text NOT NULL,
    fingerprint text NOT NULL,
    state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending','approved','declined','removed')),
    -- The DevOps turn that proposed it goes on once it is approved.
    run_id uuid REFERENCES runs ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    decided_at timestamptz,
    CHECK ((state='pending') = (decided_at IS NULL))
);
CREATE UNIQUE INDEX trusted_devices_live ON trusted_devices(lower(address)) WHERE state IN ('pending','approved');

-- Answers to a woken turn's questions wake a second turn for the same
-- message, which answers on its thread.
DROP INDEX runs_role_message;
CREATE INDEX runs_role_message ON runs(role_message);

-- A box to look at that DevOps cleans, or is about to: nothing waits for the
-- owner. A saved sign-in and a paused machine are never DevOps's.
CREATE FUNCTION box_in_hand(look jsonb, paused boolean) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN look->>'devops' IS NULL
        THEN NOT paused AND look->>'reason' IS DISTINCT FROM 'credentials'
        ELSE EXISTS(SELECT FROM runs r WHERE r.id=(look->>'devops')::uuid
            AND (r.status IN ('queued','running') OR (r.status='blocked' AND r.resume_at IS NOT NULL))) END
$$;

-- Who can still use a role's chats there: a member of the project, for its
-- DevOps an admin, and the server owner for the server's.
CREATE FUNCTION role_open(project uuid, chat_role text, login text) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN project IS NULL THEN chat_role='OPS' AND login='local'
        ELSE EXISTS(SELECT FROM members m WHERE m.project_id=project AND m.login=role_open.login
            AND (chat_role<>'OPS' OR m.role='admin')) END
$$;
CREATE OR REPLACE VIEW waiting_questions AS
    SELECT q.* FROM questions q WHERE q.status='open' AND role_open(q.project_id,q.role,q.owner_login);
