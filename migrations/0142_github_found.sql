-- Projects connect to GitHub by themselves from their checkout
-- (src/github/found.rs).

-- The GitHub repository the checkout's `origin` names; '' names none. Kept,
-- because it is not read again once others work in the project.
CREATE TABLE github_found (
    project_id uuid PRIMARY KEY REFERENCES projects ON DELETE CASCADE,
    name text NOT NULL CHECK (length(name) <= 140)
);
ALTER TABLE github_projects
    -- Connected from the checkout, not by a person.
    ADD COLUMN found boolean NOT NULL DEFAULT false;

-- The latest work of a chat that changes files, for its Git icon.
CREATE INDEX changing_turns ON runs(conversation_id,created_at DESC)
    WHERE kind IN ('build','sprint') AND sprint_run IS NULL;
