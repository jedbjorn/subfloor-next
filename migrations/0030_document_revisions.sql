-- Current content stays in documents. Each successful edit archives only
-- its predecessor, so an upgrade never fabricates missing history.
CREATE TABLE document_revisions (
    document_id uuid REFERENCES documents ON DELETE CASCADE,
    revision int,
    updated_at timestamptz NOT NULL,
    title text NOT NULL,
    body text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('spec','doc')),
    feature_id uuid REFERENCES features ON DELETE SET NULL,
    retired boolean NOT NULL,
    PRIMARY KEY (document_id, revision)
);

-- A review is private to the original Ask. Its source ID is historical.
-- Pruning shared history or removing the document cannot change the input.
CREATE TABLE spec_reviews (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    document_id uuid NOT NULL,
    revision int NOT NULL,
    title text NOT NULL,
    body text NOT NULL CHECK (octet_length(body) <= 32768)
);
CREATE INDEX reviews_by_document ON spec_reviews(document_id);
