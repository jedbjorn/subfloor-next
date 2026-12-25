-- A redline is a chat file: a picture the person marked up in the viewer
-- (web/src/redline.ts). Attached to a spec it outlives its chat and turns on
-- the spec's feature get it. It goes the moment that work is done, with no
-- seven days: these are throwaways. `files::shred` takes the bytes from disk
-- and sets `bytes` to 0; the name stays, as for any chat file.
ALTER TABLE chat_files
    ADD COLUMN redline boolean NOT NULL DEFAULT false,
    ADD COLUMN spec_id uuid REFERENCES documents ON DELETE SET NULL,
    ADD CONSTRAINT chat_files_spec CHECK (spec_id IS NULL OR redline);
CREATE INDEX chat_files_spec ON chat_files(spec_id) WHERE spec_id IS NOT NULL;
CREATE INDEX chat_files_shred ON chat_files(id) WHERE redline AND deleted_at IS NOT NULL AND bytes>0;

CREATE FUNCTION redlines_end(specs uuid[]) RETURNS void LANGUAGE sql AS $$
    UPDATE chat_files SET deleted_at=now() WHERE spec_id=ANY(specs) AND deleted_at IS NULL
$$;

CREATE FUNCTION redlines_of(feature uuid) RETURNS void LANGUAGE sql AS $$
    SELECT redlines_end(ARRAY(SELECT id FROM documents WHERE feature_id=feature))
$$;

-- A sprint freezes its spec at its conclusion, as a new document. That ends the
-- card's redlines only where it surely used them up: the card has one current
-- spec and no other build or sprint is under way or waiting to resume. In every
-- other case, a mini-sprint too, they wait for the card or the spec to close.
CREATE FUNCTION redline_concluded() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM redlines_of(r.feature_id) FROM runs r
    WHERE r.id=NEW.run_id AND r.kind='sprint' AND r.feature_id IS NOT NULL
      AND (SELECT count(*) FROM documents d WHERE d.feature_id=r.feature_id AND d.kind='spec'
              AND NOT d.frozen AND NOT d.retired)=1
      AND NOT EXISTS(SELECT FROM runs o WHERE o.feature_id=r.feature_id AND o.id<>r.id AND o.kind IN ('build','sprint')
              AND (o.status IN ('queued','running') OR (o.status='blocked' AND o.resume_at IS NOT NULL)));
    RETURN NULL;
END $$;
CREATE TRIGGER redline_concluded AFTER INSERT ON delivery_documents
    FOR EACH ROW EXECUTE FUNCTION redline_concluded();

-- The card is marked shipped or retired.
CREATE FUNCTION redline_card() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM redlines_of(NEW.id);
    RETURN NULL;
END $$;
CREATE TRIGGER redline_card AFTER UPDATE OF status ON features
    FOR EACH ROW WHEN (NEW.status IN ('shipped','retired') AND OLD.status NOT IN ('shipped','retired'))
    EXECUTE FUNCTION redline_card();

-- The spec itself is frozen, retired, deleted or no longer a spec.
CREATE FUNCTION redline_spec() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM redlines_end(ARRAY[OLD.id]);
    IF TG_OP='DELETE' THEN
        RETURN OLD;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER redline_spec_closed AFTER UPDATE OF frozen,retired,kind ON documents
    FOR EACH ROW WHEN (NEW.frozen OR NEW.retired OR NEW.kind<>'spec') EXECUTE FUNCTION redline_spec();
CREATE TRIGGER redline_spec_deleted BEFORE DELETE ON documents
    FOR EACH ROW EXECUTE FUNCTION redline_spec();

-- A tile says that it is a redline, and which spec has it.
CREATE OR REPLACE FUNCTION chat_file_items(run uuid, input uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object('id',id,'name',name,'bytes',bytes,'kind',kind,
        'deleted',CASE WHEN deleted_at IS NOT NULL THEN true END,'sight',sight,
        'redline',CASE WHEN redline THEN true END,'spec',spec_id)) ORDER BY position)
    FROM chat_files WHERE run_id=run AND input_id IS NOT DISTINCT FROM input
$$;
