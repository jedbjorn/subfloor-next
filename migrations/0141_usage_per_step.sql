-- One usage row for each step of reviewed work, not one for each step name:
-- every review round after the third records `recheck2` and every repair after
-- the second `repair2`, and each may be on another provider and another day.
-- `part` is the step's own run, the same when a restart begins it again. A
-- single turn and the work's `lead` keep '': one row a run.
ALTER TABLE model_usage
    ADD COLUMN part text NOT NULL DEFAULT '',
    DROP CONSTRAINT model_usage_pkey,
    ADD PRIMARY KEY (run_id, step, part);
