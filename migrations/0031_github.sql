-- No project opts in on upgrade. The revision survives disconnect so that
-- a delayed request can't silently reconnect an old repository.
CREATE TABLE github_projects (
    project_id uuid PRIMARY KEY REFERENCES projects ON DELETE CASCADE,
    revision bigint NOT NULL,
    repository text NOT NULL,
    ci text NOT NULL CHECK (ci IN ('off','advisory','required')),
    required jsonb NOT NULL
);

-- One private comparison and one previous PR per approval. Rebinding clears
-- both. Revoking a member removes that member's receipts, even on reinvite.
CREATE TABLE github_receipts (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES github_projects ON DELETE CASCADE,
    login text NOT NULL,
    fingerprint bytea NOT NULL,
    revision bigint NOT NULL,
    receipt jsonb NOT NULL,
    previous jsonb,
    FOREIGN KEY (project_id, login) REFERENCES members ON DELETE CASCADE
);
CREATE INDEX github_receipts_member ON github_receipts(project_id, login);
