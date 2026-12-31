-- Between the last test and publishing, REV uses what was built.
ALTER TABLE releases DROP CONSTRAINT releases_step_check;
ALTER TABLE releases ADD CONSTRAINT releases_step_check
    CHECK (step IN ('check','build','files','test','drive','sign','upload','publish','compare','done')),
    -- What it said: {answer,fixes,flags}. Another build starts without one.
    ADD COLUMN drive jsonb;
-- A live drive's turn, by the build it uses (releases.test_batch). REV's, in
-- the chat that started the release: that chat's own session and model go on
-- as if it was not there.
ALTER TABLE runs ADD COLUMN live_drive uuid
    CHECK (live_drive IS NULL OR (kind='ask' AND parent_run IS NULL));
CREATE INDEX runs_live_drive ON runs(live_drive,created_at) WHERE live_drive IS NOT NULL;
