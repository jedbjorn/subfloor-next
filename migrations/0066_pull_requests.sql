-- The host's own pull requests: one per approved run, and later one per
-- work item. A row is written only once GitHub has both the pushed branch
-- and an open PR, so a failed push or a refused PR leaves nothing behind.
-- The PR watcher and merge slices add their columns beside these.
CREATE TABLE pull_requests (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    item_id uuid,
    repository text NOT NULL,
    number integer NOT NULL CHECK (number > 0),
    branch text NOT NULL CHECK (branch ~ '^sf/[a-z0-9][a-z0-9-]{0,62}$'),
    base_sha text NOT NULL CHECK (base_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    head_sha text NOT NULL CHECK (head_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    pushed_tree text NOT NULL CHECK (pushed_tree ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    approved_tree text CHECK (approved_tree ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    state text NOT NULL DEFAULT 'open' CHECK (state IN ('open','closed','merged')),
    draft boolean NOT NULL,
    opened_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (run_id),
    UNIQUE (item_id),
    UNIQUE (project_id, branch)
);
CREATE INDEX pull_requests_project ON pull_requests(project_id);
