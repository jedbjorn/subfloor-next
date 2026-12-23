-- The person, or the planner on their word, pauses a sprint or one of its
-- units (src/delivery/manage.rs): a step that runs ends, the next one waits.
ALTER TABLE runs ADD COLUMN on_hold boolean NOT NULL DEFAULT false;
ALTER TABLE work_items ADD COLUMN on_hold boolean NOT NULL DEFAULT false;

-- Whether the next step of this work waits for that. A unit the sprint
-- launched waits with it; what a person sends in the unit's chat does not.
CREATE FUNCTION work_on_hold(r runs) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT r.on_hold OR (r.sprint_launched AND EXISTS(SELECT FROM runs s JOIN work_items w ON w.run_id=s.id
        WHERE s.id=r.sprint_run AND w.id=r.sprint_item AND (s.on_hold OR w.on_hold)))
$$;
