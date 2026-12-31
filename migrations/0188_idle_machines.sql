-- A test machine that is a VM of this server runs while it is used and is off
-- otherwise. A rolling machine can name its VM too.
ALTER TABLE test_boxes
    DROP CONSTRAINT test_boxes_snapshot_vm,
    DROP CONSTRAINT test_boxes_power_check,
    ADD CONSTRAINT test_boxes_vm CHECK ((hypervisor_id IS NULL) = (domain IS NULL)
        AND (reset='rolling' OR domain IS NOT NULL)),
    ADD CONSTRAINT test_boxes_power_check
        CHECK (power IN ('off','starting','running','paused','unknown')),
    -- The VM's own ID: a name can be given to another VM.
    ADD COLUMN domain_uuid uuid,
    -- When the server last asked an unlinked machine which VM it is.
    -- Infinity: the owner took the link back.
    ADD COLUMN vm_checked timestamptz NOT NULL DEFAULT '-infinity',
    -- Last seen in use, or found running. The shutdown counts from here.
    ADD COLUMN used_at timestamptz NOT NULL DEFAULT now(),
    -- The server was short of memory: no new try before this.
    ADD COLUMN start_after timestamptz NOT NULL DEFAULT '-infinity',
    -- Released projects whose compiled code goes at the next start.
    ADD COLUMN to_clear uuid[] NOT NULL DEFAULT '{}';
