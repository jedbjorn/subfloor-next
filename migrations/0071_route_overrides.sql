-- The model for a reviewed step: the operator's pick, then the sprint
-- planner's, then the preset with automatic fallback. A pick applies from
-- that seat's next step for the rest of the work. The latest pick wins.
CREATE TABLE route_overrides (
    id bigserial PRIMARY KEY,
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('PLN','DEV','REV')),
    unit int CHECK (unit IS NULL OR (role='DEV' AND unit BETWEEN 1 AND 10)),
    provider text NOT NULL CHECK (provider IN ('codex','claude')),
    model text CHECK (model IS NULL OR length(model) BETWEEN 1 AND 200),
    effort text CHECK (effort IS NULL OR length(effort) BETWEEN 1 AND 40),
    set_by text NOT NULL CHECK (set_by IN ('operator','planner')),
    -- The planner turn whose reply carried the operator's instruction.
    set_by_run uuid REFERENCES runs ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    CHECK (set_by='planner' OR set_by_run IS NULL)
);
CREATE INDEX route_overrides_run ON route_overrides(run_id, role, created_at DESC);

-- "Switch now": the operator stopped the running step of this seat to
-- continue it on the pick. The step's dispatcher reads this and ends the turn.
ALTER TABLE runs ADD COLUMN switch_requested text CHECK (switch_requested IN ('PLN','DEV','REV'));

-- A single turn (Ask or unreviewed Build) that ended at a usage limit. It
-- does not resume; the reset is kept for the one-line report.
ALTER TABLE runs ADD COLUMN limited jsonb CHECK (limited IS NULL OR jsonb_typeof(limited)='object');
