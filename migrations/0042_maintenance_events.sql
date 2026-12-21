-- Each project needs fresh, explicit consent even when maintenance was
-- already on. Never derive the destination project from a path in a body.
ALTER TABLE maintenance_projects
    ADD COLUMN event_revision uuid NOT NULL DEFAULT gen_random_uuid(),
    ADD COLUMN event_action text NOT NULL DEFAULT 'off' CHECK(event_action IN ('off','sync','prepare')),
    ADD COLUMN event_pin bytea,
    ADD COLUMN event_repository bigint UNIQUE CHECK(event_repository>0),
    ADD COLUMN event_installation bigint CHECK(event_installation>0),
    ADD COLUMN event_enabled timestamptz,
    ADD CHECK(CASE WHEN event_action='off' THEN
        (event_pin,event_repository,event_installation,event_enabled) IS NULL
        ELSE (event_pin,event_repository,event_installation,event_enabled) IS NOT NULL AND mode<>'off'
            AND (event_action='sync' OR mode IN ('prepare','drive')) END);

-- Use a separate revision from manual sync and from ntfy. A stale enable
-- must fail even after the setting is changed back to its previous value.
CREATE FUNCTION event_revision(s maintenance_projects, pin bytea) RETURNS text
LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(encode(sha256(uuid_send(s.event_revision) ||
        CASE WHEN s.event_action='off' THEN coalesce(pin,''::bytea) ELSE ''::bytea END),'hex'),'')
$$;

CREATE FUNCTION change_maintenance_events() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.event_revision := gen_random_uuid();
    IF NEW.policy<>OLD.policy OR NEW.event_action='off' THEN
        NEW.event_action := 'off';
        NEW.event_pin := NULL;
        NEW.event_repository := NULL;
        NEW.event_installation := NULL;
        NEW.event_enabled := NULL;
    ELSE
        NEW.event_enabled := clock_timestamp();
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER change_maintenance_events BEFORE UPDATE OF policy,event_action ON maintenance_projects
    FOR EACH ROW EXECUTE FUNCTION change_maintenance_events();

CREATE FUNCTION disarm_maintenance_events() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE target uuid;
BEGIN
    IF TG_TABLE_NAME='projects' THEN
        target := NEW.id;
    ELSIF TG_TABLE_NAME='github_projects' THEN
        target := NEW.project_id;
    ELSIF TG_TABLE_NAME='model_presets' THEN
        IF coalesce(NEW.login,OLD.login)<>'local' OR coalesce(NEW.role,OLD.role)<>'REV'
            OR coalesce(NEW.workload,OLD.workload)<>'medium' THEN RETURN NULL; END IF;
        target := coalesce(NEW.project_id,OLD.project_id);
    END IF;
    UPDATE maintenance_projects SET event_action='off' WHERE target IS NULL OR project_id=target;
    RETURN NULL;
END $$;
CREATE TRIGGER disarm_event_lead AFTER UPDATE OF revision ON maintenance_lead
    FOR EACH ROW WHEN (OLD.revision<>NEW.revision) EXECUTE FUNCTION disarm_maintenance_events();
CREATE TRIGGER disarm_event_reviewer AFTER INSERT OR DELETE OR UPDATE ON model_presets
    FOR EACH ROW EXECUTE FUNCTION disarm_maintenance_events();
CREATE TRIGGER disarm_event_environment AFTER UPDATE OF environment_revision,mode ON projects
    FOR EACH ROW WHEN ((OLD.environment_revision,OLD.mode)<>(NEW.environment_revision,NEW.mode))
    EXECUTE FUNCTION disarm_maintenance_events();
CREATE TRIGGER disarm_event_binding AFTER UPDATE OF revision ON github_projects
    FOR EACH ROW WHEN (OLD.revision<>NEW.revision) EXECUTE FUNCTION disarm_maintenance_events();

-- Consume the exact body independently of the unsigned delivery header.
-- Keep small opaque keys and typed, private receipts, never the envelope.
CREATE TABLE maintenance_event_keys (
    digest bytea PRIMARY KEY CHECK(octet_length(digest)=32)
);
CREATE TABLE maintenance_events (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    revision uuid NOT NULL,
    repository_id bigint NOT NULL CHECK(repository_id>0),
    source text NOT NULL CHECK(source IN ('alert','pr')),
    number integer NOT NULL CHECK(number>0),
    updated_at timestamptz NOT NULL,
    received_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    status text NOT NULL DEFAULT 'held' CHECK(status IN ('held','synced','queued')),
    reason text NOT NULL DEFAULT 'Import unconfirmed. Sync GitHub to check the latest items.',
    run_id uuid UNIQUE REFERENCES maintenance_attempts,
    started_on date,
    UNIQUE (repository_id,source,number,updated_at),
    UNIQUE (project_id,started_on),
    CHECK ((status='queued')=(run_id IS NOT NULL) AND (run_id IS NULL)=(started_on IS NULL))
);
CREATE INDEX maintenance_event_recent ON maintenance_events(revision,received_at DESC);

-- GitHub supplies the item update in the signed body. The relay's header
-- and the local arrival time provide no evidence of when that update occurred.
CREATE FUNCTION maintenance_event_fresh(updated timestamptz) RETURNS boolean
LANGUAGE sql STABLE AS $$
    SELECT updated BETWEEN statement_timestamp()-interval '10 minutes' AND statement_timestamp()
$$;

-- Manual work retains the same authorization. An automatic assignment also
-- needs its original event authorization during dispatch, repairs and review.
CREATE OR REPLACE VIEW current_maintenance AS
    SELECT a.run_id,i.project_id,i.repository,a.github_revision,a.facts,a.pulls,
        CASE WHEN e.id IS NOT NULL THEN p.event_pin END AS event_pin,
        e.revision AS event_revision,e.repository_id AS event_repository,
        to_char(e.updated_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS"Z"') AS event_updated
    FROM maintenance_attempts a
    JOIN maintenance_items i ON i.id=a.item_id AND i.project_id=a.project_id
    JOIN maintenance_projects p ON p.project_id=i.project_id AND p.policy=a.policy
    JOIN members m ON m.project_id=p.project_id AND m.login=p.login AND m.role='admin'
    JOIN github_projects g ON g.project_id=i.project_id AND lower(g.repository)=i.repository
    JOIN maintenance_lead l ON l.revision=a.model_revision
    LEFT JOIN maintenance_events e ON e.run_id=a.run_id
    WHERE p.mode IN ('prepare','drive') AND a.github_revision=g.revision AND i.open AND i.facts=a.facts
        AND (e.id IS NULL OR (p.event_revision=e.revision AND p.event_action='prepare'
            AND e.project_id=i.project_id AND e.number=i.number AND e.source=i.source
            AND e.repository_id=p.event_repository));
