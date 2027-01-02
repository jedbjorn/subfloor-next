ALTER TABLE runs ADD COLUMN direct_candidate jsonb,
    ADD COLUMN box_waits uuid[] NOT NULL DEFAULT '{}';

CREATE FUNCTION finish_box_wait() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status='running' AND OLD.status<>'running' THEN
        NEW.box_waits := '{}';
        IF NEW.parent_run IS NULL AND NEW.direct_candidate IS NULL THEN
            NEW.machine_wait_since := NULL;
        END IF;
    ELSIF NEW.status NOT IN ('running','queued') THEN
        IF NEW.status IN ('failed','blocked','cancelled') AND OLD.direct_candidate IS NOT NULL THEN
            NEW.answer := coalesce(nullif(NEW.answer,''),concat_ws(E'\n\n',
                nullif(OLD.direct_candidate->>'earlier',''),nullif(OLD.direct_candidate->>'answer','')));
            NEW.diff := coalesce(nullif(NEW.diff,''),OLD.direct_candidate->>'diff','');
        END IF;
        NEW.direct_candidate := NULL;
        NEW.box_waits := '{}';
        NEW.machine_wait_since := NULL;
    END IF;
    RETURN NEW;
END $$;

CREATE TRIGGER finish_box_wait BEFORE UPDATE OF status ON runs
    FOR EACH ROW EXECUTE FUNCTION finish_box_wait();

-- Contention for the same box is handled after admission to the check queue.
DROP INDEX acceptance_machine;

CREATE INDEX runs_waiting_for_machine ON runs(parent_run)
    WHERE status IN ('queued','running') AND NOT cancel_requested AND machine_wait_since IS NOT NULL;
CREATE INDEX acceptance_waiting_for_machine ON acceptance_checks(login)
    WHERE status IN ('queued','running') AND NOT cancel_requested AND machine_wait_since IS NOT NULL;

CREATE VIEW machine_waits AS
    SELECT step.login,step.project_id,step.conversation_id,step.run_id,step.role,
           step.since,step.detail,NULL::uuid AS check_id,
           step.since+interval '15 minutes' AS due
    FROM (
        SELECT DISTINCT ON (i.id) i.owner_login AS login,i.project_id,i.conversation_id,
               i.id AS run_id,i.role,s.machine_wait_since AS since,s.progress AS detail
        FROM runs s JOIN check_in i ON i.id=coalesce(s.parent_run,s.id)
        WHERE s.status IN ('queued','running') AND NOT s.cancel_requested AND s.machine_wait_since IS NOT NULL
          AND i.status IN ('queued','running') AND NOT i.cancel_requested
        ORDER BY i.id,s.machine_wait_since,s.id
    ) step
    UNION ALL
    SELECT a.login,a.project_id,c.id,r.id,c.role,a.machine_wait_since,a.detail,a.id,
           a.machine_wait_since+interval '15 minutes'
    FROM acceptance_checks a JOIN members m ON m.project_id=a.project_id AND m.login=a.login
    JOIN runs r ON r.id=a.run_id
    JOIN conversations c ON c.id=r.conversation_id AND c.project_id=a.project_id AND c.owner_login=a.login
    WHERE a.status IN ('queued','running') AND NOT a.cancel_requested AND a.machine_wait_since IS NOT NULL;

DO $$ BEGIN
    EXECUTE 'CREATE OR REPLACE VIEW waiting AS '||rtrim(pg_get_viewdef('waiting'::regclass),'; ')||$v$
    UNION ALL
    SELECT 'you',login,project_id,conversation_id,run_id,role,'machine_wait','machine_wait',
           coalesce('check-'||check_id,run_id::text),since,true
    FROM machine_waits WHERE due<=now()$v$;
END $$;
