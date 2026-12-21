CREATE TABLE project_skills (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects,
    name text NOT NULL,
    description text NOT NULL,
    body text NOT NULL,
    trigger text NOT NULL CHECK(trigger IN ('manual','always','ask','build','sprint')),
    enabled boolean NOT NULL,
    everyone boolean NOT NULL,
    revision int NOT NULL DEFAULT 1,
    UNIQUE(project_id,name),
    UNIQUE(project_id,id)
);
-- Removing a member revokes their assignments. An empty set of explicit
-- assignments must never silently become "everyone".
CREATE TABLE skill_assignments (
    project_id uuid NOT NULL,
    skill_id uuid NOT NULL,
    login text NOT NULL,
    PRIMARY KEY (skill_id, login),
    FOREIGN KEY (project_id,skill_id) REFERENCES project_skills(project_id,id) ON DELETE CASCADE,
    FOREIGN KEY (project_id,login) REFERENCES members(project_id,login) ON DELETE CASCADE
);
ALTER TABLE runs ADD COLUMN skills text[] NOT NULL DEFAULT '{}';
