-- A candidate that goes to review opens its draft pull request by itself, so
-- CI and REV run at the same time (src/github/draft.rs). On by default; a
-- project admin turns it off under Settings → GitHub.
ALTER TABLE projects ADD COLUMN draft_prs boolean NOT NULL DEFAULT true;

-- GitHub refused a draft at this revision of the connection: some plans have
-- none for private repositories. Pull requests there open as ordinary ones,
-- marked not reviewed all the same. A changed connection asks once more.
ALTER TABLE github_projects ADD COLUMN no_drafts_revision bigint;

-- One row per run whose pull request the host keeps in step with its rounds.
-- next_at is the queue: set when a round goes to review, when REV approves
-- and when a check goes red. note is the one line shown while GitHub does
-- not have the latest round.
CREATE TABLE draft_pulls (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    next_at timestamptz,
    -- Counts requests, so one made while the host was at it is not lost.
    turn bigint NOT NULL DEFAULT 0,
    failures integer NOT NULL DEFAULT 0 CHECK (failures >= 0),
    note text CHECK (length(note) <= 400)
);
CREATE INDEX draft_pulls_due ON draft_pulls(next_at) WHERE next_at IS NOT NULL;
CREATE INDEX draft_pulls_project ON draft_pulls(project_id) WHERE note IS NOT NULL;

-- The commits the host made for a run's branch, oldest first: the first on
-- the base, each repair round on the one before. Written before the push, so
-- a restart in between sends the same commit to the same branch. It also
-- tells the PR check that a branch of several commits is the host's own.
CREATE TABLE branch_commits (
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    position integer NOT NULL CHECK (position > 0),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    repository text NOT NULL,
    branch text NOT NULL CHECK (branch ~ '^sf/[a-z0-9][a-z0-9-]{0,62}$'),
    base_sha text NOT NULL CHECK (base_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    parent_sha text NOT NULL CHECK (parent_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    tree text NOT NULL CHECK (tree ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    head_sha text NOT NULL CHECK (head_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    -- Unix seconds and the message: with the tree and parent, the whole commit.
    made_at bigint NOT NULL,
    message text NOT NULL,
    pushed_at timestamptz,
    PRIMARY KEY (run_id, position)
);
CREATE INDEX branch_commits_head ON branch_commits(project_id, head_sha);

ALTER TABLE pull_requests
    -- What our part of the text on GitHub says: 'draft' or 'reviewed' and the
    -- tree. It follows approved_tree, which is what the merge goes by. NULL is
    -- a pull request from before this: its text stays as it is.
    ADD COLUMN described text,
    DROP CONSTRAINT pull_requests_merge_wait_check,
    ADD CONSTRAINT pull_requests_merge_wait_check CHECK (merge_wait IN ('checks_running',
        'checks_failed','approval','blocked','rule','behind','conflicted','head_moved','github',
        'closed','binding','authority','approval_changed','refused','review'));
