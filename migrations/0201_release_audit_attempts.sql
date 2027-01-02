-- Each unfinished portion keeps its own retry count and time. Completed
-- portions are already recorded by the block hashes in given.
ALTER TABLE leak_audits ADD COLUMN read_attempts jsonb NOT NULL DEFAULT '{}';
