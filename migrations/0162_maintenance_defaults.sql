-- A project has one maintenance operator. Following that person's default
-- is explicit. Keep every previously selected mode, including Off, pinned.
ALTER TABLE maintenance_projects ADD COLUMN follow_default boolean NOT NULL DEFAULT false;
ALTER TABLE maintenance_lead
    ADD COLUMN default_mode text CHECK (default_mode IN ('off','track','prepare','drive')),
    ADD COLUMN default_revision bigint NOT NULL DEFAULT 0;

-- Detaching a repository or losing admin access already turns maintenance
-- off. Break the subscription too, so another default edit cannot revive it.
CREATE OR REPLACE FUNCTION clear_maintenance() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE maintenance_projects SET mode='off',follow_default=false,revision=revision+1,policy=gen_random_uuid(),
        checked_at=NULL,alerts=NULL,prs=NULL WHERE project_id=OLD.project_id;
    RETURN NEW;
END $$;

CREATE OR REPLACE FUNCTION revoke_maintenance() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE maintenance_projects SET mode='off',follow_default=false,revision=revision+1,policy=gen_random_uuid(),
        checked_at=NULL,alerts=NULL,prs=NULL WHERE project_id=OLD.project_id AND login=OLD.login;
    RETURN NEW;
END $$;
