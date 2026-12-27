-- Browsing a chat never changes its sort order, its session or its assignment.
CREATE TABLE current_chats (
    project_id uuid NOT NULL,
    login text NOT NULL,
    role text NOT NULL CHECK (role IN ('PLN','DEV','REV')),
    lane integer NOT NULL CHECK (lane>0),
    conversation_id uuid NOT NULL REFERENCES conversations ON DELETE CASCADE,
    PRIMARY KEY (project_id,login,role,lane),
    FOREIGN KEY (project_id,login) REFERENCES members ON DELETE CASCADE
);
CREATE INDEX current_chat ON current_chats(conversation_id);
CREATE INDEX agent_chats ON conversations (project_id,owner_login,role,coalesce(lane,0),updated_at DESC,id DESC)
    WHERE role<>'OPS';

-- A chat left without a label can use a real recorded turn, never today's
-- roster or a different role's stage. Leave genuinely unnumbered history alone.
WITH assigned AS (
    SELECT DISTINCT ON (c.id) c.id,r.lane
    FROM conversations c JOIN runs e ON e.conversation_id=c.id
    JOIN runs r ON r.id=e.id OR (r.parent_run=e.id AND r.seat=c.role)
    WHERE c.lane IS NULL AND c.role IN ('PLN','DEV','REV') AND r.lane IS NOT NULL
    ORDER BY c.id,r.created_at,r.id
)
UPDATE conversations c SET lane=a.lane FROM assigned a WHERE c.id=a.id;

-- An interactive PLN launch can have a separate DEV envelope. Planning,
-- spec repairs and the conclusion all belong to the same coordinator.
ALTER TABLE runs ADD COLUMN planner_lane integer CHECK (planner_lane>0);
