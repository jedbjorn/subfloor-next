-- A place may keep the line a secret was seen in, without the secret and with
-- its neighbours only where nothing is in doubt (vault::detect::passage). They serve the open warning only:
-- they go when it is handled in any way, and when their chat is deleted.
CREATE FUNCTION exposure_forget(places jsonb, chats uuid[]) RETURNS jsonb
LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(jsonb_agg(CASE WHEN chats IS NULL OR (p->>'chat')::uuid=ANY(chats)
        THEN p-'passage' ELSE p END ORDER BY i),'[]')
    FROM jsonb_array_elements(places) WITH ORDINALITY t(p,i)
$$;

CREATE FUNCTION exposure_handled() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.sightings := exposure_forget(NEW.sightings,NULL);
    RETURN NEW;
END $$;
CREATE TRIGGER exposure_handled BEFORE INSERT OR UPDATE ON exposure_findings
    FOR EACH ROW WHEN (NEW.status='handled') EXECUTE FUNCTION exposure_handled();

CREATE FUNCTION exposure_chats_deleted() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE exposure_findings f SET sightings=exposure_forget(f.sightings,ARRAY(SELECT id FROM gone))
    WHERE EXISTS (SELECT FROM jsonb_array_elements(f.sightings) p JOIN gone ON gone.id=(p->>'chat')::uuid
                  WHERE p ? 'passage');
    RETURN NULL;
END $$;
CREATE TRIGGER exposure_chats_deleted AFTER DELETE ON conversations
    REFERENCING OLD TABLE AS gone FOR EACH STATEMENT EXECUTE FUNCTION exposure_chats_deleted();
