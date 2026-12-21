-- Machine identity belongs to the server. An assignment, its enabled packs
-- and its verification procedure belong to one project.
CREATE TABLE dev_machines (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('local', 'vm', 'tailscale')),
    address text NOT NULL DEFAULT '',
    platform text NOT NULL CHECK (platform IN ('linux','windows','macos','unknown')),
    runner text NOT NULL DEFAULT '',
    checked_at timestamptz,
    observation jsonb,
    revision bigint NOT NULL DEFAULT 1,
    CHECK ((kind='local') = (lower(name)='local')),
    CHECK (kind<>'local' OR (address='' AND runner='' AND platform='linux'))
);
CREATE UNIQUE INDEX machine_name ON dev_machines(lower(name));
CREATE UNIQUE INDEX machine_address ON dev_machines(kind,lower(address)) WHERE address<>'';
CREATE UNIQUE INDEX machine_runner ON dev_machines(lower(runner)) WHERE runner<>'';
INSERT INTO dev_machines(id,name,kind,platform)
VALUES ('00000000-0000-0000-0000-000000000001','Local','local','linux');
-- Legacy labels are unconfigured. Never guess a VM domain or network address.
INSERT INTO dev_machines(name,kind,platform)
SELECT min(dev),'vm','unknown' FROM projects WHERE lower(dev)<>'local' GROUP BY lower(dev);

CREATE TABLE project_environments (
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    machine_id uuid NOT NULL REFERENCES dev_machines,
    verify text NOT NULL DEFAULT '',
    packs text[] NOT NULL DEFAULT '{}',
    revision bigint NOT NULL DEFAULT 1,
    PRIMARY KEY (project_id,machine_id)
);
INSERT INTO project_environments(project_id,machine_id,verify)
SELECT p.id,m.id,CASE WHEN lower(p.dev)=lower(m.name) THEN p.verify ELSE '' END
FROM projects p JOIN dev_machines m ON m.kind='local' OR lower(m.name)=lower(p.dev);

ALTER TABLE projects
    ADD COLUMN machine_id uuid NOT NULL DEFAULT '00000000-0000-0000-0000-000000000001',
    ADD COLUMN environment_revision bigint NOT NULL DEFAULT 1;
UPDATE projects p SET machine_id=m.id,dev=m.name FROM dev_machines m WHERE lower(p.dev)=lower(m.name);
ALTER TABLE projects ADD CONSTRAINT active_assignment
    FOREIGN KEY (id,machine_id) REFERENCES project_environments(project_id,machine_id)
    DEFERRABLE INITIALLY DEFERRED;

-- Keep the target and procedure of each run, even after a project moves.
ALTER TABLE runs
    ADD COLUMN machine_id uuid,
    ADD COLUMN environment_revision bigint NOT NULL DEFAULT 0,
    ADD COLUMN packs text[] NOT NULL DEFAULT '{}';
UPDATE runs r SET machine_id=p.machine_id, environment_revision=1
FROM conversations c JOIN projects p ON p.id=c.project_id
WHERE c.id=r.conversation_id AND lower(r.dev)=lower(p.dev) AND r.verify=p.verify;
CREATE INDEX machine_assignments ON project_environments(machine_id);
