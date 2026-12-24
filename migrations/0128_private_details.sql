-- Private details on their way to a public repository (src/github/boundary.rs).

-- What GitHub last said about the repository. NULL: not known, which counts
-- as public.
ALTER TABLE github_projects
    ADD COLUMN private boolean,
    ADD COLUMN private_at timestamptz;

-- Words a project's admins never want posted. Read by them only.
CREATE TABLE github_words (
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    word text NOT NULL CHECK (btrim(word)<>''),
    stand_in text CHECK (btrim(stand_in)<>''),
    PRIMARY KEY (project_id, word)
);

-- What the host replaced, for the line beside the pull request: findings as
-- in github_refusals, so places, kinds, stand-ins and keyed digests, never a
-- value. And why DEV left some in, for the person who decides.
CREATE TABLE github_replaced (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    files jsonb NOT NULL DEFAULT '[]',
    texts jsonb NOT NULL DEFAULT '[]',
    answers jsonb NOT NULL DEFAULT '[]'
);
