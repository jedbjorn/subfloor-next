-- Only the server owner can have a conversation outside a project.
-- Project roles keep their existing non-null project boundary.
ALTER TABLE conversations
    ALTER COLUMN project_id DROP NOT NULL,
    DROP CONSTRAINT conversations_role_check,
    ADD CONSTRAINT conversation_scope CHECK (
        (project_id IS NOT NULL AND role IN ('DEV','ADM','PLN','REV'))
        OR (project_id IS NULL AND role='OPS' AND owner_login='local')
    );

ALTER TABLE operators ADD COLUMN ops_choice jsonb
    CHECK (ops_choice IS NULL OR login='local');

-- One request namespace for the server owner. Keep project request keys
-- and foreign keys intact, including their required project and login.
CREATE TABLE ops_requests (
    request_id uuid PRIMARY KEY,
    payload_hash bytea NOT NULL,
    run_id uuid NOT NULL UNIQUE REFERENCES runs ON DELETE CASCADE
);
