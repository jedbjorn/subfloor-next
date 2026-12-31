-- Keep the engine's receipts across the holder's cleanup turn and host restarts.
ALTER TABLE box_leases ADD COLUMN return_log jsonb NOT NULL DEFAULT '{}';

CREATE TABLE box_drift (
    machine_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE,
    line text NOT NULL,
    first_seen timestamptz NOT NULL DEFAULT now(),
    last_seen timestamptz NOT NULL DEFAULT now(),
    sightings bigint NOT NULL DEFAULT 1,
    PRIMARY KEY (machine_id,line)
);

CREATE TABLE box_leftovers (
    machine_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    lease_id uuid NOT NULL,
    line text NOT NULL,
    outcome text NOT NULL CHECK (outcome IN ('moved','ended','still there')),
    at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (lease_id,line)
);
CREATE INDEX box_leftovers_project ON box_leftovers(project_id,at);
CREATE INDEX box_leftovers_machine ON box_leftovers(machine_id,at);

CREATE TABLE box_blocks (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    machine_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE,
    opened_at timestamptz NOT NULL DEFAULT now(),
    closed_at timestamptz,
    lease_id uuid,
    project_id uuid REFERENCES projects ON DELETE SET NULL,
    role text,
    ending text,
    event_id bigint REFERENCES box_events ON DELETE SET NULL,
    next_actor text NOT NULL,
    since timestamptz NOT NULL DEFAULT now(),
    findings jsonb NOT NULL,
    tried jsonb NOT NULL DEFAULT '[]'
);
CREATE UNIQUE INDEX box_block_open ON box_blocks(machine_id) WHERE closed_at IS NULL;
CREATE INDEX box_blocks_machine ON box_blocks(machine_id,opened_at);

-- Fixed repairs also report their failure in note, without changing reason.
CREATE FUNCTION box_next_actor(finding jsonb) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE
        WHEN finding->>'reason' IN ('credentials','unreachable','no_answer')
          OR jsonb_array_length(coalesce(finding->'credentials','[]')) > 0
          OR finding->'residue' ? 'The box account needs passwordless sudo.'
          OR (finding->>'ending' IS NULL AND (finding->>'note' IN ('The box account needs passwordless sudo.', 'Remove the saved credentials first.')
          OR finding->>'note' LIKE 'The test box did not answer.%'
          OR finding->>'note' LIKE 'The test box is offline.%')) THEN 'person'
        WHEN finding->>'reason' IN ('setup','access','capability')
          AND finding->>'ending' IS NULL AND finding->>'repair' IS DISTINCT FROM 'blocked' THEN 'engine'
        ELSE 'DevOps' END
$$;

-- The machine is authoritative, including first contact, resets and repairs.
-- A retry stamp alone is not another look or a new handoff.
CREATE FUNCTION box_block_state() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    actor text;
    loan box_leases;
    latest jsonb;
BEGIN
    IF NEW.state='idle' THEN
        UPDATE box_blocks SET closed_at=now(), findings='{}',
            tried=tried || jsonb_build_array(jsonb_build_object('who','engine','at',extract(epoch FROM now())::bigint,'line','Machine idle'))
            WHERE machine_id=NEW.machine_id AND closed_at IS NULL;
        RETURN NEW;
    END IF;
    actor := box_next_actor(NEW.look);
    latest := CASE WHEN NEW.look->>'ending' IS NULL THEN NEW.look ELSE NEW.look-'note' END;
    UPDATE box_blocks SET findings=latest,
        since=CASE WHEN next_actor=actor THEN since ELSE now() END, next_actor=actor
        WHERE machine_id=NEW.machine_id AND closed_at IS NULL;
    IF NOT FOUND THEN
        SELECT * INTO loan FROM box_leases WHERE machine_id=NEW.machine_id;
        INSERT INTO box_blocks(machine_id,lease_id,project_id,role,ending,next_actor,findings,tried)
        VALUES(NEW.machine_id,loan.id,loan.project_id,coalesce(loan.role,CASE WHEN loan.why='Dev check' THEN 'Dev check' ELSE loan.holder_kind END),
            coalesce(loan.ending,NEW.look->>'ending'),
            actor,latest,coalesce(loan.return_log->'tried',
                jsonb_build_array(jsonb_build_object('who','engine','at',extract(epoch FROM now())::bigint,'line',NEW.look->>'reason'))));
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER box_block_state AFTER INSERT OR UPDATE OF state,look ON test_boxes
    FOR EACH ROW EXECUTE FUNCTION box_block_state();

UPDATE test_boxes SET state=state WHERE state='needs_look';
