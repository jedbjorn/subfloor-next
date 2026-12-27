-- A guest's Tailscale node ID, not its name, owns the box and its images.
-- Existing boxes are bound on the first unambiguous live observation.
-- live/online are scheduling hints, never authorization to dispatch.
ALTER TABLE test_boxes
    ADD COLUMN peer_id text UNIQUE,
    ADD COLUMN live boolean NOT NULL DEFAULT false,
    ADD COLUMN online boolean NOT NULL DEFAULT false,
    ADD COLUMN platform text NOT NULL DEFAULT 'unknown';

-- Keep all existing dev target IDs, assignments and verification history.
-- Commands through an alias must share the same reservation and return.
CREATE TABLE box_aliases (
    machine_id uuid PRIMARY KEY REFERENCES dev_machines ON DELETE CASCADE,
    box_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE
);
CREATE INDEX box_aliases_guest ON box_aliases (box_id);
INSERT INTO box_aliases SELECT machine_id, machine_id FROM test_boxes;
