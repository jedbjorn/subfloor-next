-- One private, host-configured destination. A pin identifies the exact
-- profile the owner enabled. No URL, login, topic or token is stored here.
ALTER TABLE maintenance_projects
    ADD COLUMN notify_revision uuid NOT NULL DEFAULT gen_random_uuid(),
    ADD COLUMN notify_pin bytea;

-- Role loss and repository changes also replace the maintenance policy.
CREATE FUNCTION disconnect_maintenance_notify() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.notify_pin := NULL;
    NEW.notify_revision := gen_random_uuid();
    RETURN NEW;
END $$;
CREATE TRIGGER disconnect_maintenance_notify BEFORE UPDATE OF policy ON maintenance_projects
    FOR EACH ROW WHEN (OLD.policy<>NEW.policy) EXECUTE FUNCTION disconnect_maintenance_notify();

-- An enable request is stale after a profile change. An off request is
-- still valid for this opt-in if the owner removed the profile.
CREATE FUNCTION notify_revision(s maintenance_projects, pin bytea) RETURNS text
LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(encode(sha256(uuid_send(s.notify_revision) ||
        CASE WHEN s.notify_pin IS NULL THEN coalesce(pin,''::bytea) ELSE ''::bytea END),'hex'),'')
$$;

-- Stamp only newly authorized work. The first claim consumes the stamp
-- before networking. Even a crash with a lost response cannot replay it.
ALTER TABLE maintenance_attempts ADD COLUMN notify_revision uuid;
CREATE TABLE maintenance_notifications (
    event_id uuid PRIMARY KEY,
    run_id uuid NOT NULL REFERENCES maintenance_attempts,
    revision uuid NOT NULL,
    attempted_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    kind text NOT NULL CHECK (kind IN ('integration','blocked','deployment')),
    accepted boolean NOT NULL DEFAULT false,
    CHECK ((event_id=run_id)=(kind<>'deployment'))
);
CREATE INDEX maintenance_last_notify ON maintenance_notifications(revision,attempted_at DESC);

-- Only a separate, proven integration and an explicit human decision can
-- populate this view. A passing pre-merge candidate cannot do so.
CREATE VIEW maintenance_deployment_signals AS
    SELECT NULL::uuid AS run_id,NULL::uuid AS decision_id,NULL::timestamptz AS confirmed_at WHERE false;
