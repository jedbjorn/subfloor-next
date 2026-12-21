-- A successful sprint adds a snapshot beside the working drafts. Existing
-- specs keep their current revision and remain editable.
ALTER TABLE documents ADD COLUMN frozen boolean NOT NULL DEFAULT false
    CHECK (NOT frozen OR kind = 'spec');

-- Keep the private run and the original issue identity out of shared records.
-- Renaming or resolving a flag must not create another one on the next review.
CREATE TABLE delivery_flags (
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    title_key text NOT NULL,
    flag_id uuid NOT NULL UNIQUE REFERENCES flags,
    PRIMARY KEY (run_id, title_key)
);

CREATE TABLE delivery_documents (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    spec_id uuid NOT NULL UNIQUE REFERENCES documents,
    doc_id uuid NOT NULL UNIQUE REFERENCES documents,
    CHECK (spec_id <> doc_id)
);
