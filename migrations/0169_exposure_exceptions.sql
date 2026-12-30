-- A rule and key with structural labels, or the finding's salted fingerprint
-- for exact matches. NULL project is the owner's server scope, not a wildcard.
-- Keep disabled rows so past matches still have a name after removal.
CREATE TABLE exposure_exceptions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    pattern jsonb NOT NULL,
    builtin text,
    enabled boolean NOT NULL DEFAULT true,
    added_by text
);
CREATE UNIQUE INDEX exposure_one_per_pattern ON exposure_exceptions
    (coalesce(project_id, '00000000-0000-0000-0000-000000000000'), pattern);

-- A warning without a safe shape must never become a rule for every
-- private key, for example. Old sightings also lack a key name.
CREATE FUNCTION exposure_pattern(p jsonb, rule text, fp text) RETURNS jsonb
LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN p ? 'shape' THEN p
        ELSE coalesce(nullif(p,'null'), jsonb_build_object('rule',rule))
            || jsonb_build_object('fingerprint',fp) END
$$;

CREATE TABLE exposure_matches (
    id bigserial PRIMARY KEY,
    exception_id uuid NOT NULL REFERENCES exposure_exceptions ON DELETE CASCADE,
    at timestamptz NOT NULL DEFAULT now(),
    surface text NOT NULL,
    direction text NOT NULL,
    chat uuid,
    run uuid,
    owner_login text
);
CREATE INDEX exposure_matches_history ON exposure_matches (exception_id, id DESC);

-- board_stop uses extract(epoch), which can include fractional seconds.
-- The two Python calls are source code in the project's test fixtures.
CREATE FUNCTION exposure_defaults(project uuid) RETURNS void LANGUAGE sql AS $$
    INSERT INTO exposure_exceptions(project_id, builtin, pattern)
    SELECT project, label, jsonb_build_object('rule','password or token assignment','key',name,'shape',shape)
    FROM (VALUES
        ('Board marker','token','uuid slash word slash digits'),
        ('Board marker','token','uuid slash word slash digits dot digits'),
        ('Python random hex call','secret','word dot word underscore word open digits close'),
        ('Python UUID call','token','word open word dot word digits open close close')
    ) defaults(label,name,shape)
$$;
SELECT exposure_defaults(id) FROM projects;
SELECT exposure_defaults(NULL);
CREATE FUNCTION seed_exposure_defaults() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM exposure_defaults(NEW.id);
    RETURN NEW;
END $$;
CREATE TRIGGER project_exposure_defaults AFTER INSERT ON projects
    FOR EACH ROW EXECUTE FUNCTION seed_exposure_defaults();
