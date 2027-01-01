-- The vault key locked with a password (src/vault/password.rs).
ALTER TABLE vault_keys
    -- What is still to do with the key files a change replaced, if the server
    -- ended before it was done: delete the readable ones with the last
    -- update's database copy, or keep the replaced file beside the new one.
    ADD COLUMN old_files text CHECK (old_files IN ('drop','keep')),
    -- The owner chose to go without a password.
    ADD COLUMN go_without boolean NOT NULL DEFAULT false;
-- Stored before the first password: copies of the readable key from then
-- still open this value, until it is rotated.
ALTER TABLE vault_entries ADD COLUMN was_readable boolean NOT NULL DEFAULT false;
ALTER TABLE vault_events DROP CONSTRAINT vault_events_action_check,
    ADD CONSTRAINT vault_events_action_check CHECK (action IN ('create','rotate','reveal','delete','import','reset','edit','test',
        'open','set','changed','recovered'));
-- What a queued research run waits for, beside a usage limit.
ALTER TABLE research_runs ADD COLUMN held text;
