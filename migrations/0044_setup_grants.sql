-- An operations assignment spends its authority once. Ordinary project
-- questions have no setup grant. The owner OPS scope has no project.
ALTER TABLE runs
    ADD COLUMN setup_grant uuid,
    ADD COLUMN setup_taken boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT project_setup_turn CHECK
        (setup_grant IS NULL OR (kind='ask' AND job_parent IS NULL AND NOT wake_on_jobs));

-- Removing and restoring admin rights ends the former grant, just as
-- removing a member and inviting them back does.
CREATE FUNCTION renew_member_grant() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.grant_id := gen_random_uuid();
    RETURN NEW;
END $$;
CREATE TRIGGER renew_member_grant BEFORE UPDATE OF role ON members
    FOR EACH ROW WHEN (OLD.role IS DISTINCT FROM NEW.role)
    EXECUTE FUNCTION renew_member_grant();

-- Reattaching an inactive target can restore the same settings revision.
ALTER TABLE project_environments
    ADD COLUMN assignment_id uuid NOT NULL DEFAULT gen_random_uuid();

-- Owner-only counts for a single target, including work accepted before
-- a project switched away. Background jobs always use the local sandbox.
CREATE FUNCTION dev_work_counts(target uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'selected',(SELECT count(*) FROM projects WHERE machine_id=target),
        'running',count(*) FILTER(WHERE status='running'),
        'queued',count(*) FILTER(WHERE status='queued'),
        'follow_ups',count(*) FILTER(WHERE status='follow_up'),
        'background',CASE WHEN target='00000000-0000-0000-0000-000000000001'
            THEN (SELECT count(*) FROM background_jobs WHERE state IN ('queued','running')) ELSE 0 END
    ) FROM machine_work WHERE machine_id=target
$$;
