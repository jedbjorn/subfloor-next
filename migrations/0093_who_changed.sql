-- Who changed a planning record last, for the people and agents of its
-- project. Kept beside the record's number: undoing a v1 import compares the
-- records' own rows. A record from before this has no name until someone
-- changes it: nothing here guesses one.
ALTER TABLE stream_numbers ADD COLUMN changed_by text, ADD COLUMN changed_via text, ADD COLUMN changed_at timestamptz;
ALTER TABLE feature_numbers ADD COLUMN changed_by text, ADD COLUMN changed_via text, ADD COLUMN changed_at timestamptz;
ALTER TABLE document_numbers ADD COLUMN changed_by text, ADD COLUMN changed_via text, ADD COLUMN changed_at timestamptz;
ALTER TABLE flag_numbers ADD COLUMN changed_by text, ADD COLUMN changed_via text, ADD COLUMN changed_at timestamptz;
ALTER TABLE document_revisions ADD COLUMN changed_by text, ADD COLUMN changed_via text;

-- A transaction that changes records names its person, and the role whose
-- chat it came from (`teammates::acting`). A change without one clears the name.
CREATE FUNCTION credit_change() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    person text := nullif(current_setting('subfloor.person',true),'');
    via text := nullif(current_setting('subfloor.via',true),'');
    at timestamptz := CASE WHEN person IS NOT NULL THEN clock_timestamp() END;
BEGIN
    IF person IS NULL THEN
        IF TG_OP='INSERT' THEN RETURN NULL; END IF;
        via := NULL;
    END IF;
    CASE TG_TABLE_NAME
        WHEN 'streams' THEN UPDATE stream_numbers SET changed_by=person,changed_via=via,changed_at=at WHERE stream_id=NEW.id;
        WHEN 'features' THEN UPDATE feature_numbers SET changed_by=person,changed_via=via,changed_at=at WHERE feature_id=NEW.id;
        WHEN 'documents' THEN UPDATE document_numbers SET changed_by=person,changed_via=via,changed_at=at WHERE document_id=NEW.id;
        WHEN 'flags' THEN UPDATE flag_numbers SET changed_by=person,changed_via=via,changed_at=at WHERE flag_id=NEW.id;
    END CASE;
    RETURN NULL;
END $$;
-- After assign_*_number: triggers of one event run by name.
CREATE TRIGGER credit_stream AFTER INSERT OR UPDATE ON streams FOR EACH ROW EXECUTE FUNCTION credit_change();
CREATE TRIGGER credit_feature AFTER INSERT OR UPDATE ON features FOR EACH ROW EXECUTE FUNCTION credit_change();
CREATE TRIGGER credit_document AFTER INSERT OR UPDATE ON documents FOR EACH ROW EXECUTE FUNCTION credit_change();
CREATE TRIGGER credit_flag AFTER INSERT OR UPDATE ON flags FOR EACH ROW EXECUTE FUNCTION credit_change();

-- The only member of a project, or null when there are more. Names are left
-- out for them: read it once per query, never per row.
CREATE FUNCTION sole_member(project uuid) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT min(login) FROM members WHERE project_id=project HAVING count(*)=1
$$;

-- The name to show for `login`: null without one and for the sole member.
-- `owner` is the server owner's name as the app shows it (`teammates::owner`).
CREATE FUNCTION credit(login text, via text, sole text, owner text) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN login IS DISTINCT FROM sole
        THEN CASE login WHEN 'local' THEN owner ELSE login END||coalesce(' via '||via,'') END
$$;

-- Builds and sprints that run or wait, for what teammates work on now.
CREATE INDEX open_work ON runs(conversation_id)
    WHERE status IN ('queued','running','blocked') AND kind IN ('build','sprint');

-- Who decided and when, in a few characters. A rule from a v1 import has
-- none: the import does not say who made it.
CREATE FUNCTION decision_by(d decisions, sole text, owner text) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN NOT EXISTS(SELECT FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id
            WHERE l.kind='decision' AND l.id=d.id AND i.undone_at IS NULL)
        THEN credit(d.author,NULL,sole,owner)||' '||to_char(d.created_at AT TIME ZONE 'UTC','YYYY-MM-DD') END
$$;
