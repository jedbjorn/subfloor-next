-- A finding is one machine revision. It can be observed again without
-- dispatching its administrative operation twice. Keep no project input
-- or command output in the shared history.
CREATE TABLE box_repairs (
    machine_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE,
    revision bigint NOT NULL,
    actor text NOT NULL DEFAULT 'server-devops',
    reason text NOT NULL,
    tools text[] NOT NULL,
    opened_at timestamptz NOT NULL DEFAULT now(),
    action text[],
    outcome text CHECK (outcome IN ('started','refused','exited','timed_out','uncertain')),
    code integer,
    observed_at timestamptz,
    next_probe timestamptz,
    verified_at timestamptz,
    PRIMARY KEY (machine_id,revision)
);

-- A failed host repair appears once in the existing owner attention list.
CREATE OR REPLACE FUNCTION box_in_hand(look jsonb, paused boolean)
RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN look->>'repair'='blocked' THEN false
        WHEN look->>'devops' IS NULL
        THEN NOT paused AND look->>'reason' IN ('access','setup','capability') AND look->>'ending' IS NULL
        ELSE EXISTS(SELECT FROM runs r WHERE r.id=(look->>'devops')::uuid
            AND (r.status IN ('queued','running') OR (r.status='blocked' AND r.resume_at IS NOT NULL))) END
$$;

-- Owner rechecks and the driver clear the same finding. An operation's
-- original outcome, including an unknown one, is never rewritten by proof.
CREATE FUNCTION box_repair_verified() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE box_repairs SET verified_at=now(),observed_at=now(),next_probe=NULL
      WHERE machine_id=OLD.machine_id AND revision=OLD.revision AND verified_at IS NULL;
    RETURN NEW;
END
$$;
CREATE TRIGGER box_repair_verified AFTER UPDATE OF state ON test_boxes
    FOR EACH ROW WHEN (OLD.state='needs_look' AND NEW.state='idle')
    EXECUTE FUNCTION box_repair_verified();

-- Set only while returning the first, known failed repeatable check.
-- No command or checkout is ever stored for replay after a host restart.
ALTER TABLE box_leases ADD COLUMN retry_tool text;
