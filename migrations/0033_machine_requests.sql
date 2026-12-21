-- Keep one current request per project, separate from ordinary project state.
-- Cancelling clears the contents but retains the revision for stale editors.
CREATE TABLE machine_requests (
    project_id uuid PRIMARY KEY REFERENCES projects ON DELETE CASCADE,
    revision bigint NOT NULL DEFAULT 1,
    requester text REFERENCES operators,
    kind text CHECK (kind IN ('vm','tailscale')),
    platform text CHECK (platform IN ('linux','windows','macos')),
    packs text[] NOT NULL DEFAULT '{}',
    note text NOT NULL DEFAULT '' CHECK (length(note)<=300),
    requested_at timestamptz,
    status text NOT NULL CHECK (status IN ('pending','cancelled','offered','blocked')),
    -- A past answer must not prevent detaching or forgetting the machine.
    machine_id uuid,
    answer text NOT NULL DEFAULT '' CHECK (length(answer)<=300),
    answered_at timestamptz,
    CHECK ((status='pending') = (requester IS NOT NULL)),
    CHECK ((status='offered') = (machine_id IS NOT NULL)),
    CHECK ((status IN ('offered','blocked')) = (answered_at IS NOT NULL))
);

CREATE VIEW machine_request_details AS
    SELECT r.project_id,r.revision,r.status,r.kind,r.platform,r.packs,r.requested_at,
           CASE WHEN status<>'cancelled' THEN
               (to_jsonb(r)-'requester') || jsonb_build_object('project_name',p.name)
           END AS request
    FROM machine_requests r JOIN projects p ON p.id=r.project_id;

CREATE FUNCTION cancel_machine_request(project uuid, author text DEFAULT NULL) RETURNS void LANGUAGE sql AS $$
    UPDATE machine_requests SET revision=revision+1,status='cancelled',requester=NULL,
        kind=NULL,platform=NULL,packs='{}',note='',requested_at=NULL
    WHERE project_id=project AND status='pending' AND (author IS NULL OR requester=author)
$$;

-- Re-adding a former admin must not revive an old request.
CREATE FUNCTION revoke_machine_request() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP='DELETE' OR NEW.role<>'admin' THEN
        PERFORM cancel_machine_request(OLD.project_id,OLD.login);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER revoke_machine_request AFTER DELETE OR UPDATE OF role ON members
    FOR EACH ROW WHEN (OLD.role='admin') EXECUTE FUNCTION revoke_machine_request();
