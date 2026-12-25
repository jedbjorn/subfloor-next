-- The server clears away a chat's worktree once its work is merged, and once
-- the chat is closed or was quiet for a week. What matters is here or in the
-- remote repository; the folder can go (src/worktrees.rs).

-- One row for a chat whose worktree the server removed. While `restored_at` is
-- NULL this row is the truth and any folder at its path is a leftover of a
-- removal or a restore that was cut off.
CREATE TABLE worktree_states (
    conversation_id uuid PRIMARY KEY REFERENCES conversations ON DELETE CASCADE,
    removed_at timestamptz NOT NULL DEFAULT now(),
    restored_at timestamptz,
    -- Merged work: a commit of the default branch that holds it. The next
    -- worktree starts from the default branch, never from before this.
    landed text CHECK (landed ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    -- Other work, to put back exactly: its recorded base, its HEAD, the tree of
    -- every file Git would keep, and the patch from HEAD to that tree.
    base text CHECK (base ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    head text CHECK (head ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    tree text CHECK (tree ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    patch bytea,
    -- What the host brought into it (`subfloor-keep`).
    brought text,
    CHECK (num_nulls(base,head,tree) IN (0,3)),
    CHECK (restored_at IS NOT NULL OR (landed IS NULL) <> (tree IS NULL))
);

-- Changes in the worktree of merged work that are neither in the merge nor in
-- the run's own patch: one binary patch on `tree` for 30 days. `patch` is NULL
-- when it could not be kept; then the names and sizes are what is left.
CREATE TABLE worktree_leftovers (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    saved_at timestamptz NOT NULL DEFAULT now(),
    tree text NOT NULL,
    patch bytea,
    -- [{path,size,dropped}], at most the 200 largest, and how many there were.
    -- One that is `dropped` is not in the patch.
    files jsonb NOT NULL,
    count integer NOT NULL,
    size bigint NOT NULL
);
CREATE INDEX worktree_leftovers_run ON worktree_leftovers(run_id);
CREATE INDEX worktree_leftovers_expiry ON worktree_leftovers(saved_at) WHERE patch IS NOT NULL;

-- Files the server brought from a worktree's shared/ to the project's shared/.
-- They go 30 days later when nobody changed them. A folder it made has no
-- size and goes once it is empty.
CREATE TABLE shared_files (
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    path text NOT NULL,
    size bigint,
    modified_ns bigint,
    arrived_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, path),
    CHECK ((size IS NULL) = (modified_ns IS NULL))
);
CREATE INDEX shared_files_expiry ON shared_files(arrived_at);
