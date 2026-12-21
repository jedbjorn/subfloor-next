-- Optional imports stay out of projects, state and provider context. Only
-- closed, reserialized snapshots may be stored. Clear rotates the revision.
CREATE TABLE diagnostics (
    project_id uuid PRIMARY KEY REFERENCES projects ON DELETE CASCADE,
    revision uuid NOT NULL DEFAULT gen_random_uuid(),
    current_window jsonb,
    previous_window jsonb,
    CHECK (current_window IS NULL OR (jsonb_typeof(current_window->'observed_at')='number'
        AND current_window ? 'observed_at' AND octet_length(current_window::text)<=2048)),
    CHECK (previous_window IS NULL OR (current_window IS NOT NULL AND previous_window ? 'observed_at'
        AND jsonb_typeof(previous_window->'observed_at')='number'
        AND previous_window->'observed_at' < current_window->'observed_at'
        AND octet_length(previous_window::text)<=2048))
);

-- A fresh grant cannot bring back a prior import or its write revision.
CREATE FUNCTION revoke_diagnostics() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='DELETE' OR NEW.role<>'admin' THEN
        DELETE FROM diagnostics WHERE project_id=OLD.project_id;
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER revoke_diagnostics AFTER DELETE OR UPDATE OF role ON members
    FOR EACH ROW WHEN (OLD.login='local' AND OLD.role='admin') EXECUTE FUNCTION revoke_diagnostics();

-- A fixed-size ring covers accepted, rejected and denied requests, even
-- under concurrent imports. Only authenticated identities go into login.
CREATE SEQUENCE diagnostics_slot AS smallint MAXVALUE 256 CYCLE;
CREATE TABLE diagnostics_audit (
    slot smallint PRIMARY KEY DEFAULT nextval('diagnostics_slot'),
    project_id uuid NOT NULL,
    login text NOT NULL,
    loopback boolean NOT NULL,
    operation text NOT NULL CHECK (operation IN ('show','import','clear')),
    outcome smallint NOT NULL CHECK (outcome IN (200,400,403,409,500)),
    requested_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
