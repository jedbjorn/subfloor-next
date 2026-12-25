-- Global defaults. Each value is a project's own, else the global one, else
-- the one this release suggests. What is not stored follows the next.

-- A person's model preset for a role and workload, for every project without
-- its own (src/models/presets.rs).
CREATE TABLE global_presets (
    login text NOT NULL REFERENCES operators ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('DEV','ADM','REV','PLN')),
    workload text NOT NULL CHECK (workload IN ('big','medium','quick','question')),
    provider text NOT NULL,
    model text,
    effort text,
    fallback jsonb,
    PRIMARY KEY (login, role, workload),
    CHECK (provider IN ('codex','claude') OR (provider='opencode' AND model IS NOT NULL))
);

-- What a person's work in a project runs on: the project's preset, else their
-- global one. Everything that resolves a preset reads this.
CREATE VIEW effective_presets AS
    SELECT project_id,login,role,workload,provider,model,effort,fallback,
        follow_revision IS NOT NULL AS follow_latest,'project'::text AS source
    FROM model_presets
    UNION ALL
    SELECT m.project_id,m.login,g.role,g.workload,g.provider,g.model,g.effort,g.fallback,false,'global'
    FROM members m JOIN global_presets g USING (login)
    WHERE NOT EXISTS (SELECT FROM model_presets p WHERE p.project_id=m.project_id AND p.login=m.login
        AND p.role=g.role AND p.workload=g.workload);

-- The server owner's global Medium feature REV preset is the maintenance
-- reviewer of every project without its own (as in 0042 and 0051).
CREATE FUNCTION disarm_following_events() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF coalesce(NEW.login,OLD.login)='local' AND coalesce(NEW.role,OLD.role)='REV'
        AND coalesce(NEW.workload,OLD.workload)='medium' THEN
        UPDATE maintenance_projects s SET event_action='off' WHERE NOT EXISTS (
            SELECT FROM model_presets p WHERE p.project_id=s.project_id AND p.login='local'
                AND p.role='REV' AND p.workload='medium');
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER disarm_event_global_reviewer AFTER INSERT OR DELETE OR UPDATE ON global_presets
    FOR EACH ROW EXECUTE FUNCTION disarm_following_events();

-- Delivery defaults hold the parts somebody set: quick, medium, big, sprint
-- and review_rounds.
CREATE TABLE global_delivery_defaults (
    login text PRIMARY KEY REFERENCES operators ON DELETE CASCADE,
    policies jsonb NOT NULL
);
-- A saved part equal to the built-in default was never a choice: it follows.
UPDATE delivery_defaults d SET policies=coalesce((
    SELECT jsonb_object_agg(key,value) FROM jsonb_each(d.policies) WHERE NOT (
        (key IN ('quick','medium','big') AND value=
            '{"review":false,"repairs":0,"live_drive":false,"max_units":1,"helpers":[]}'::jsonb)
        OR (key='sprint' AND (value='null'::jsonb OR value=
            '{"review":true,"repairs":1,"live_drive":false,"max_units":1,"helpers":[]}'::jsonb))
        OR (key='review_rounds' AND value='5'::jsonb))
),'{}'::jsonb);
DELETE FROM delivery_defaults WHERE policies='{}'::jsonb;

-- What only the server owner sets for every project (src/server_defaults.rs).
CREATE TABLE server_defaults (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    draft_prs boolean,
    -- The team a new project starts with. Existing projects keep theirs.
    team text CHECK (team IN ('solo','small','large'))
);
INSERT INTO server_defaults DEFAULT VALUES;

-- A project follows unless it turned draft pull requests off.
ALTER TABLE projects ALTER COLUMN draft_prs DROP NOT NULL, ALTER COLUMN draft_prs DROP DEFAULT;
UPDATE projects SET draft_prs=NULL WHERE draft_prs;
CREATE FUNCTION draft_prs_on(own boolean) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT coalesce(own,(SELECT draft_prs FROM server_defaults),true)
$$;

-- Command access (0076) can follow the suggested mode too. 'approve' was the
-- shipped value, so it follows.
ALTER TABLE command_settings ALTER COLUMN mode DROP NOT NULL, ALTER COLUMN mode DROP DEFAULT;
UPDATE command_settings SET mode=NULL WHERE mode='approve';
