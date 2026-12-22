-- The secret check on what goes to GitHub (src/github/boundary.rs). Never a
-- value: a refusal keeps places, kinds, vault entry IDs and, for an unknown
-- key, an HMAC under this install's salt, which is kept outside the database.
CREATE TABLE github_refusals (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    -- One per approved run: the last answer of the check.
    run_id uuid NOT NULL UNIQUE REFERENCES runs ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    repository text NOT NULL,
    findings jsonb NOT NULL CHECK (jsonb_typeof(findings) = 'array' AND jsonb_array_length(findings) > 0),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX github_refusals_project ON github_refusals (project_id);

-- Values a person allowed in one repository. A vault value is refused
-- whatever is here.
CREATE TABLE github_allowed (
    repository text NOT NULL CHECK (repository = lower(repository)),
    digest text NOT NULL CHECK (digest ~ '^[0-9a-f]{64}$'),
    kind text NOT NULL CHECK (length(kind) <= 80),
    allowed_by text NOT NULL,
    allowed_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (repository, digest)
);

-- Sent as one commit on what GitHub had, without the unsent commits under it.
ALTER TABLE pull_requests ADD COLUMN squashed boolean NOT NULL DEFAULT false;
