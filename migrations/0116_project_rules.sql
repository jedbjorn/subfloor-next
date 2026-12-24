-- The few absolute rules of a project (src/rules.rs). A project admin writes
-- them; an agent can only propose one, which no shell is given.
CREATE TABLE project_rules (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    body text NOT NULL CHECK (btrim(body)<>''),
    proposed boolean NOT NULL DEFAULT false,
    -- Who wrote it as it stands, and the role whose chat proposed it.
    changed_by text NOT NULL,
    changed_via text,
    created_at timestamptz NOT NULL DEFAULT now(),
    changed_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX project_rules_project ON project_rules(project_id,created_at,id);

-- The rules a native session was last told in a message, as a digest: a
-- session that has other ones is told the current ones again. Only projects
-- that have or had rules leave rows here.
CREATE TABLE session_rules (
    session_id uuid PRIMARY KEY,
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    seen text NOT NULL
);
CREATE INDEX session_rules_project ON session_rules(project_id);

-- When this project's own instruction files (AGENTS.md, CLAUDE.md) were gone
-- through. No shell is given them any more.
ALTER TABLE projects ADD COLUMN instructions_sorted_at timestamptz;

ALTER TABLE run_record_writes DROP CONSTRAINT run_record_writes_kind_check,
    ADD CONSTRAINT run_record_writes_kind_check CHECK (kind IN ('flag','feature','document','decision','rule'));
