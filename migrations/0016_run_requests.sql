-- Reserve a submission before creating a conversation. The run and its
-- receipt commit together. Failed validation releases the key on rollback.
CREATE TABLE run_requests (
    project_id uuid NOT NULL REFERENCES projects,
    login text NOT NULL REFERENCES operators,
    request_id uuid NOT NULL,
    payload_hash bytea NOT NULL,
    run_id uuid NOT NULL UNIQUE REFERENCES runs ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    PRIMARY KEY (project_id, login, request_id)
);
