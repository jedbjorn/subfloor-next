-- The plan is immutable for a build. Names need not be unique.
-- Rebuilding the artifacts starts a new test batch, not a server restart.
ALTER TABLE releases ADD COLUMN test_batch uuid NOT NULL DEFAULT gen_random_uuid();
ALTER TABLE box_release_actions
    ADD COLUMN test_batch uuid,
    ADD COLUMN test_index integer,
    ALTER COLUMN lease_id DROP NOT NULL,
    ADD CONSTRAINT release_test_location CHECK (
        lease_id IS NOT NULL OR machine_id='00000000-0000-0000-0000-000000000001');
CREATE UNIQUE INDEX release_test_passed ON box_release_actions(test_batch,test_index)
    WHERE state='exited' AND code=0 AND test_index IS NOT NULL;
