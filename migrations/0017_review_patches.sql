-- The latest candidate stays in runs.diff, including a repair that reverts to
-- the base. Move each displaced patch to private storage in the same statement.
CREATE TABLE delivery_patches (
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    round int NOT NULL CHECK (round > 0),
    diff text NOT NULL CHECK (octet_length(diff) BETWEEN 1 AND 2097152),
    PRIMARY KEY (run_id, round)
);
