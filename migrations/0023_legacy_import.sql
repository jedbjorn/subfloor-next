-- v1 could freeze a general document as well as a spec. Preserve both the
-- original kind and the write protection checked by save_document.
ALTER TABLE documents DROP CONSTRAINT documents_check;

-- No source file, prompts, document bodies or decision text in this ledger.
CREATE TABLE legacy_imports (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects,
    imported_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    undone_at timestamptz,
    token text NOT NULL,
    summary jsonb NOT NULL,
    project_stamp bytea NOT NULL,
    fingerprint bytea NOT NULL,
    shared boolean NOT NULL DEFAULT false
);
CREATE UNIQUE INDEX one_legacy_import ON legacy_imports(project_id) WHERE undone_at IS NULL;
CREATE INDEX latest_legacy_import ON legacy_imports(project_id, imported_at DESC);

-- IDs are typed in v1. Several tasks can point at one new checklist doc.
CREATE TABLE legacy_items (
    import_id uuid REFERENCES legacy_imports,
    kind text NOT NULL CHECK (kind IN ('stream','feature','document','decision','flag','task')),
    source_id bigint NOT NULL CHECK (source_id > 0),
    id uuid NOT NULL,
    details jsonb NOT NULL,
    PRIMARY KEY (import_id, kind, source_id)
);
CREATE INDEX legacy_target ON legacy_items(id, kind);

-- Even a subsequently withdrawn invitation ends the pristine undo window.
CREATE FUNCTION legacy_shared() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE legacy_imports SET shared=true
    WHERE project_id=NEW.project_id AND undone_at IS NULL AND NOT shared;
    RETURN NEW;
END $$;
CREATE TRIGGER legacy_invited AFTER INSERT ON project_invitations
    FOR EACH ROW EXECUTE FUNCTION legacy_shared();
CREATE TRIGGER legacy_joined AFTER INSERT OR UPDATE ON members
    FOR EACH ROW EXECUTE FUNCTION legacy_shared();
