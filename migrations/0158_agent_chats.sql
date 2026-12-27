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


-- The queue and the UI consult the same assignments. A host-only step or
-- an unnamed worker never holds a numbered agent. In particular a queued
-- first turn with no assignment is not work on lane 1.
CREATE FUNCTION assignment_lane(r runs,e runs,c conversations) RETURNS integer LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN r.parent_run IS NOT NULL AND
        (r.seat IS NULL OR (e.kind='build' AND e.delivery->>'agreed'='true' AND r.seat<>'PLN'))
        THEN NULL ELSE coalesce(r.lane,
          CASE WHEN r.parent_run IS NULL OR r.seat=c.role THEN c.lane END,
          -- Siblings share an assignment, parallel units have their own
          -- envelopes. Continuing a stopped unit keeps its previous seats.
          (SELECT s.lane FROM runs s WHERE s.parent_run=r.parent_run AND s.seat=r.seat
              AND s.lane IS NOT NULL ORDER BY s.created_at DESC,s.id DESC LIMIT 1),
          CASE WHEN e.sprint_item IS NOT NULL THEN (
            SELECT s.lane FROM runs earlier JOIN runs s ON s.parent_run=earlier.id
            WHERE earlier.conversation_id=c.id AND earlier.sprint_item=e.sprint_item
              AND s.seat=r.seat AND s.lane IS NOT NULL
            ORDER BY s.created_at DESC,s.id DESC LIMIT 1) END,
          CASE WHEN r.seat='PLN' THEN e.planner_lane END,
          -- An agreed launch belongs to the actual agent that proposed it.
          (SELECT coalesce(origin.lane,source.lane) FROM launch_proposals p
            JOIN runs origin ON origin.id=p.run_id JOIN conversations source ON source.id=origin.conversation_id
            WHERE p.launched_run=e.id AND source.role=r.seat AND source.project_id=c.project_id
              AND source.owner_login=c.owner_login LIMIT 1)
        ) END
$$;

CREATE INDEX active_agent_turns ON runs (conversation_id,parent_run)
    WHERE status IN ('queued','running') AND NOT conducted;
