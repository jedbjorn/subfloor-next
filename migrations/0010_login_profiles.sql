-- A member's CLI sessions are scoped to that server identity across projects.
-- Only the server operator can use the host account's provider login.
ALTER TABLE operators ADD COLUMN profile_id uuid NOT NULL UNIQUE DEFAULT gen_random_uuid();
