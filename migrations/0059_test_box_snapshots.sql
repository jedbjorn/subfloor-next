-- Snapshot test boxes: a VM on a hypervisor the server drives with a fixed
-- set of operations. The box itself is still the tailnet device the host
-- reaches over Tailscale SSH; the VM link lives here.
ALTER TABLE test_boxes
    -- The hypervisor host: HERE is this server's own qemu:///system.
    ADD COLUMN hypervisor_id uuid REFERENCES dev_machines ON DELETE RESTRICT,
    -- Picked from the live domain list, never typed.
    ADD COLUMN domain text CHECK (domain ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$'),
    -- The power state the host last saw: off, running, paused or unknown.
    ADD COLUMN power text CHECK (power IN ('off','running','paused','unknown')),
    -- A hypervisor change in flight: {op, snapshot, lease, at}. Set before
    -- the call and cleared after it; one left behind by a restart means the
    -- outcome is unknown.
    ADD COLUMN operation jsonb,
    ADD CONSTRAINT test_boxes_snapshot_vm
        CHECK ((reset='snapshots') = (hypervisor_id IS NOT NULL AND domain IS NOT NULL));
CREATE UNIQUE INDEX test_boxes_one_domain ON test_boxes (hypervisor_id, domain)
    WHERE domain IS NOT NULL;

-- The images of a snapshot box. 'recovery' is the snapshot the owner
-- adopted: the server never deletes or overwrites it. 'fresh' is the OS
-- image the server made from it (sf-fresh-<gen>); 'ready' and 'scratch'
-- arrive later. At most one current and one previous per kind and project.
CREATE TABLE box_images (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    machine_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('recovery','fresh','ready','scratch')),
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    gen integer NOT NULL CHECK (gen >= 0),
    snapshot text NOT NULL CHECK (snapshot ~ '^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$'),
    state text NOT NULL CHECK (state IN ('candidate','current','previous')),
    base_gen integer,
    recipe_hash text,
    -- When the image's OS was last known up to date.
    os_checked_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    proven_at timestamptz,
    CHECK ((kind='ready') = (project_id IS NOT NULL)),
    -- Only server-made names can be anything but the recovery image.
    CHECK (kind='recovery' OR snapshot ~ '^sf-'),
    CHECK (kind<>'recovery' OR snapshot !~ '^sf-'),
    UNIQUE (machine_id, snapshot)
);
CREATE UNIQUE INDEX box_images_one_current ON box_images
    (machine_id, kind, coalesce(project_id, '00000000-0000-0000-0000-000000000000'::uuid))
    WHERE state='current';
CREATE UNIQUE INDEX box_images_one_previous ON box_images
    (machine_id, kind, coalesce(project_id, '00000000-0000-0000-0000-000000000000'::uuid))
    WHERE state='previous';

-- The recovery image is kept for the owner: no statement may remove it
-- while its box exists. Removing the box record leaves the VM untouched.
CREATE FUNCTION box_images_keep_recovery() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.kind='recovery' AND EXISTS(SELECT FROM test_boxes WHERE machine_id=OLD.machine_id)
        AND (TG_OP='DELETE' OR NEW.snapshot<>OLD.snapshot OR NEW.kind<>'recovery') THEN
        RAISE EXCEPTION 'the recovery image is kept';
    END IF;
    RETURN CASE WHEN TG_OP='DELETE' THEN OLD ELSE NEW END;
END $$;
CREATE TRIGGER box_images_keep_recovery BEFORE UPDATE OR DELETE ON box_images
    FOR EACH ROW EXECUTE FUNCTION box_images_keep_recovery();
