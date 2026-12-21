-- Only the loopback owner can set the common DEV lead. Lock this row
-- across admission to bound queued and running maintenance across projects.
CREATE TABLE maintenance_lead (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    revision bigint NOT NULL DEFAULT 0,
    lead jsonb
);
INSERT INTO maintenance_lead DEFAULT VALUES;

-- revision also fences in-flight scans. policy changes only on a settings
-- edit, so reading GitHub again need not interrupt an unchanged assignment.
CREATE TABLE maintenance_projects (
    project_id uuid PRIMARY KEY REFERENCES github_projects ON DELETE CASCADE,
    login text NOT NULL DEFAULT 'local' CHECK (login='local'),
    FOREIGN KEY (project_id, login) REFERENCES members ON DELETE CASCADE,
    revision bigint NOT NULL DEFAULT 1,
    policy uuid NOT NULL DEFAULT gen_random_uuid(),
    mode text NOT NULL CHECK (mode IN ('off','track','prepare','drive')),
    checked_at timestamptz,
    alerts boolean,
    prs boolean
);

CREATE FUNCTION clear_maintenance() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    -- Keep revisions monotonic across temporary loss of the admin role.
    UPDATE maintenance_projects SET mode='off',revision=revision+1,policy=gen_random_uuid(),
        checked_at=NULL,alerts=NULL,prs=NULL WHERE project_id=OLD.project_id;
    RETURN NEW;
END $$;
CREATE TRIGGER disconnect_maintenance AFTER UPDATE OF repository ON github_projects
    FOR EACH ROW WHEN (OLD.repository<>NEW.repository) EXECUTE FUNCTION clear_maintenance();
CREATE TRIGGER revoke_maintenance AFTER UPDATE OF role ON members
    FOR EACH ROW WHEN (NEW.login='local' AND NEW.role<>'admin') EXECUTE FUNCTION clear_maintenance();

-- Keep consumed authorizations and prior attempts across disconnect and
-- opt-out. Reconnection cannot replay a lost reply or silently retry work.
CREATE TABLE maintenance_requests (
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    request_id uuid NOT NULL,
    operation jsonb NOT NULL,
    PRIMARY KEY (project_id,request_id)
);
CREATE TABLE maintenance_items (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    repository text NOT NULL,
    source text NOT NULL CHECK (source IN ('alert','pr')),
    number integer NOT NULL CHECK (number>0),
    facts jsonb NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT now(),
    open boolean NOT NULL DEFAULT true,
    UNIQUE (project_id,repository,source,number)
);
CREATE TABLE maintenance_attempts (
    run_id uuid PRIMARY KEY REFERENCES runs,
    project_id uuid NOT NULL,
    request_id uuid NOT NULL,
    FOREIGN KEY (project_id,request_id) REFERENCES maintenance_requests,
    UNIQUE (project_id,request_id),
    item_id uuid NOT NULL REFERENCES maintenance_items,
    policy uuid NOT NULL,
    github_revision bigint NOT NULL,
    model_revision bigint NOT NULL,
    facts jsonb NOT NULL,
    pulls jsonb NOT NULL
);
CREATE INDEX maintenance_history ON maintenance_attempts(item_id);

-- Keep a changed repository, mode, role or model from starting a queued
-- Build, authorizing its repairs or publishing a fresh success.
CREATE VIEW current_maintenance AS
    SELECT a.run_id,i.project_id,i.repository,a.github_revision,a.facts,a.pulls
    FROM maintenance_attempts a
    JOIN maintenance_items i ON i.id=a.item_id AND i.project_id=a.project_id
    JOIN maintenance_projects p ON p.project_id=i.project_id AND p.policy=a.policy
    JOIN members m ON m.project_id=p.project_id AND m.login=p.login AND m.role='admin'
    JOIN github_projects g ON g.project_id=i.project_id AND lower(g.repository)=i.repository
    JOIN maintenance_lead l ON l.revision=a.model_revision
    WHERE p.mode IN ('prepare','drive') AND a.github_revision=g.revision AND i.open AND i.facts=a.facts;

-- Avoid grouping two manifest paths, ecosystems or target versions just
-- because the package names coincide. A PR has no trusted version tuple.
CREATE FUNCTION maintenance_target(facts jsonb) RETURNS jsonb
LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN facts->>'version' IS NOT NULL THEN
        jsonb_build_array(facts->'ecosystem',facts->'package',facts->'manifest',facts->'version')
    END
$$;

CREATE VIEW maintenance_status AS
    SELECT i.*, a.run_id, a.conversation_id,
       CASE
         WHEN NOT i.open THEN 'closed'
         WHEN a.run_id IS NULL THEN 'open'
         WHEN a.item_id<>i.id THEN 'tracked'
         WHEN a.status IN ('queued','running') THEN a.status
         WHEN a.approved AND a.facts=i.facts THEN 'integration'
         ELSE 'blocked'
       END AS state
    FROM maintenance_items i
    LEFT JOIN LATERAL (
        SELECT h.item_id,h.facts,h.run_id,r.conversation_id,r.status,
            CASE WHEN r.status='verified' THEN git_handoff(r,i.project_id,true) END AS approved
        FROM maintenance_attempts h JOIN maintenance_items t ON t.id=h.item_id
        JOIN runs r ON r.id=h.run_id JOIN conversations c ON c.id=r.conversation_id
        WHERE h.project_id=i.project_id AND c.project_id=i.project_id AND c.owner_login='local'
          AND t.repository=i.repository AND i.source='alert'
          AND (i.id=h.item_id OR maintenance_target(h.facts)=maintenance_target(i.facts))
        ORDER BY r.created_at DESC,r.id DESC LIMIT 1
    ) a ON true;
