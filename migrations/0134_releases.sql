-- Releases: what a project publishes on GitHub. An agent or a person starts
-- one; the server builds it with the project's own steps from one recorded
-- commit, signs it, publishes it and keeps what it published.
CREATE TABLE releases (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    -- Who it counts for: the person whose chat started it, or who did it.
    login text NOT NULL,
    run_id uuid REFERENCES runs ON DELETE SET NULL,
    conversation_id uuid REFERENCES conversations ON DELETE SET NULL,
    version text NOT NULL CHECK (char_length(version) BETWEEN 1 AND 64),
    notes text NOT NULL CHECK (octet_length(notes) <= 100000),
    prerelease boolean NOT NULL,
    -- Publishing this one deploys to a server, says whoever started it.
    deploys boolean NOT NULL DEFAULT false,
    -- The commit that was asked for: none is the default branch as it is.
    asked_commit text,
    -- Starts when this sprint's pull request is merged, from its merge commit.
    after_sprint uuid REFERENCES runs ON DELETE CASCADE,
    -- From here on the server's own words.
    repository text NOT NULL,
    branch text,
    commit_id text,
    tree text,
    tag text,
    -- The project's steps as they were in that commit.
    steps jsonb,
    -- waiting: for a merge, for room or for another release of the project;
    -- held: ready, and publishing waits for a person; failed: goes on or is
    -- cleaned up on request; cancelled: stopped, nothing left on GitHub.
    status text NOT NULL DEFAULT 'waiting'
        CHECK (status IN ('waiting','running','held','failed','published','cancelled')),
    step text NOT NULL DEFAULT 'check'
        CHECK (step IN ('check','build','files','test','sign','upload','publish','compare','done')),
    -- What the step works on, such as the name of a build step.
    detail text,
    problem text,
    -- Places of what must not be published, never a value.
    findings jsonb,
    -- A person said publish, where publishing deploys.
    approved_by text,
    cancel_requested boolean NOT NULL DEFAULT false,
    crashes integer NOT NULL DEFAULT 0,
    -- GitHub was away for a moment: the step goes again by itself at this
    -- time, after so many tries in a row.
    retry_at timestamptz,
    tries integer NOT NULL DEFAULT 0,
    -- [{name,size,sha256,source}]: the project's files and the server's own.
    files jsonb,
    signing_key uuid,
    release_id bigint,
    -- This release made the tag: cleaning up takes it away again.
    tag_made boolean NOT NULL DEFAULT false,
    url text,
    created_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz
);
-- One at a time per project; others wait for their turn by failing to start.
CREATE UNIQUE INDEX releases_one_active ON releases(project_id)
    WHERE status IN ('waiting','running','held');
CREATE UNIQUE INDEX releases_published ON releases(project_id, repository, version)
    WHERE status='published';
CREATE INDEX releases_recent ON releases(project_id, created_at DESC);
CREATE INDEX releases_run ON releases(run_id) WHERE run_id IS NOT NULL;
CREATE INDEX releases_conversation ON releases(conversation_id) WHERE conversation_id IS NOT NULL;
CREATE INDEX releases_after ON releases(after_sprint) WHERE after_sprint IS NOT NULL;

-- Does publishing a release deploy to a server? Nobody said: it does not.
ALTER TABLE projects ADD COLUMN release_deploys boolean;

-- A project's release signing key: made on this server, sealed like the
-- vault's values, and in no list of them. Nothing shows it, hands it out or
-- takes one in. A key that a vault reset emptied stays for its public half.
CREATE TABLE vault_signing_keys (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    sealed bytea,
    public bytea NOT NULL CHECK (octet_length(public) = 32),
    created_at timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz
);
CREATE UNIQUE INDEX vault_signing_current ON vault_signing_keys(project_id) WHERE sealed IS NOT NULL;

-- A release's tests can hold a test box, as a run does.
ALTER TABLE box_leases ADD COLUMN release_id uuid UNIQUE REFERENCES releases ON DELETE SET NULL;
ALTER TABLE box_queue ADD COLUMN release_id uuid UNIQUE REFERENCES releases ON DELETE CASCADE;
