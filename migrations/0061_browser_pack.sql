-- The Browser add-on (Playwright's pinned browser builds) and the pack
-- layer on test boxes.

-- What the host put on a box at take for the holder's packs:
-- {"hash": packs hash, "browser": version or null, "chrome": Chrome's path
-- under that version, "note": a fixed sentence for the agent or null}.
ALTER TABLE box_leases ADD COLUMN pack_layer jsonb;

-- A Ready image's pack layer, so a changed pin makes it stale like a
-- changed recipe. Ready images are built by a later slice.
ALTER TABLE box_images ADD COLUMN packs_hash text CHECK (packs_hash ~ '^[0-9a-f]{64}$');
