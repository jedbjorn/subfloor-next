-- A project's test files: inputs its tests need that do not belong in Git.
-- The bytes are on the server's disk by SHA-256, once per content.
CREATE TABLE test_files (
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    -- Relative, with '/', and valid on Windows too.
    path text NOT NULL,
    -- The path in lower case, in byte order: what is below a folder is one
    -- range of the index.
    folded text COLLATE "C" NOT NULL,
    size bigint NOT NULL CHECK (size >= 0),
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    added_by text NOT NULL,
    -- The role whose chat added it; none for a person.
    added_via text,
    added_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, path)
);
-- Two names that differ only by case are one name on Windows and macOS.
CREATE UNIQUE INDEX test_files_name ON test_files (project_id, folded);
CREATE INDEX test_files_content ON test_files (sha256);

-- A note on a file or a folder of them.
CREATE TABLE test_file_notes (
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    path text NOT NULL,
    note text NOT NULL,
    PRIMARY KEY (project_id, path)
);

-- Machines that hold a copy of a project's test files: one of a project left
-- without any is told to drop it.
CREATE TABLE test_file_copies (
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    machine_id uuid NOT NULL REFERENCES dev_machines(id) ON DELETE CASCADE,
    PRIMARY KEY (project_id, machine_id)
);

-- What a lease's box was last given, so a later command sends only what changed.
ALTER TABLE box_leases ADD COLUMN test_files text;
