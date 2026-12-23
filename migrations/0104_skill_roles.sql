-- The roles a project skill is for. Empty means every role.
ALTER TABLE project_skills ADD COLUMN roles text[] NOT NULL DEFAULT '{}'
    CHECK (roles <@ ARRAY['PLN','DEV','REV','ADM']);
