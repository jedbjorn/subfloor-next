-- The units of a sprint land on one local branch (src/conductor/landing.rs)
-- and go to GitHub in one pull request. A sprint planned before this keeps a
-- pull request per unit: its record has no "flow".
ALTER TABLE runs
    -- The commit that branch is at now. The record says it once all landed.
    ADD COLUMN sprint_branch text CHECK (sprint_branch ~ '^([0-9a-f]{40}|[0-9a-f]{64})$');
ALTER TABLE work_items
    -- The commit of the sprint branch that holds this unit.
    ADD COLUMN landed text CHECK (landed ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    -- The person went on without it.
    ADD COLUMN skipped boolean NOT NULL DEFAULT false;
