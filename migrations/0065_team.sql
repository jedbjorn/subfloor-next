-- Project mode is a team size: Solo, Small team or Large team. A Team
-- project from before keeps its PLN and REV chats as a Small team.
-- Check the deferred dev target key per statement, so the table can be
-- altered after its rows change in this transaction.
SET CONSTRAINTS ALL IMMEDIATE;
ALTER TABLE projects DROP CONSTRAINT projects_mode_check;

-- A bigger or smaller team is not a different dev environment. Only moving
-- between Solo and a team changes what agents may do, so only that disarms
-- maintenance events.
DROP TRIGGER disarm_event_environment ON projects;
CREATE TRIGGER disarm_event_environment AFTER UPDATE OF environment_revision,mode ON projects
    FOR EACH ROW WHEN ((OLD.environment_revision,OLD.mode='solo')<>(NEW.environment_revision,NEW.mode='solo'))
    EXECUTE FUNCTION disarm_maintenance_events();

UPDATE projects SET mode='small' WHERE mode='team';
ALTER TABLE projects ADD CONSTRAINT projects_mode_check CHECK (mode IN ('solo','small','large'));

-- Seats per role in each mode. ADM (one per project) and the server's
-- DevOps are not seats. Solo's REV seat is only for reviewed Builds.
CREATE FUNCTION team_size(mode text, role text) RETURNS integer LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE role
        WHEN 'PLN' THEN CASE mode WHEN 'small' THEN 1 WHEN 'large' THEN 2 ELSE 0 END
        WHEN 'DEV' THEN CASE mode WHEN 'small' THEN 2 WHEN 'large' THEN 4 ELSE 1 END
        WHEN 'REV' THEN CASE mode WHEN 'large' THEN 3 ELSE 1 END
        ELSE 0 END
$$;

-- A seat is a numbered lane of a role, such as DEV 2: a place for one turn
-- at a time with a stable label. A draining seat takes no new work and
-- closes once nothing runs on it. Closed seats stay as rows so a lane keeps
-- its number when the team grows again.
CREATE TABLE project_seats (
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('PLN','DEV','REV')),
    lane integer NOT NULL CHECK (lane >= 1),
    state text NOT NULL DEFAULT 'open' CHECK (state IN ('open','draining','closed')),
    PRIMARY KEY (project_id,role,lane)
);

-- The seat that last took a turn in this chat. Chats and their history
-- outlive their seat.
ALTER TABLE conversations ADD COLUMN lane integer CHECK (lane >= 1);

-- Work on a seat: a turn queued or running in a chat that took the seat, and
-- the REV and PLN stages a reviewed Build or a sprint runs inside its DEV
-- turn, on lane 1 until a scheduler claims those seats itself. A scheduler
-- that holds seats differently replaces this view; the drain below stays.
CREATE VIEW seat_work AS
    SELECT c.project_id,c.role,c.lane,r.id AS run_id,r.conversation_id
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status IN ('queued','running') AND c.lane IS NOT NULL
    UNION ALL
    SELECT c.project_id,s.role,1,r.id,r.conversation_id
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    CROSS JOIN (VALUES ('REV'),('PLN')) s(role)
    WHERE r.status IN ('queued','running') AND r.delivery IS NOT NULL
      AND (s.role='REV' OR r.delivery->>'planner' IS NOT NULL);

CREATE FUNCTION close_drained_seats(project uuid) RETURNS void LANGUAGE sql AS $$
    UPDATE project_seats s SET state='closed'
    WHERE s.project_id=project AND s.state='draining'
      AND NOT EXISTS (SELECT FROM seat_work w
                      WHERE w.project_id=s.project_id AND w.role=s.role AND w.lane=s.lane);
$$;

-- Growing opens lanes up to the mode's count. Shrinking marks the lanes
-- above it draining and closes those with nothing running. No work stops.
CREATE FUNCTION resize_team(project uuid) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO project_seats(project_id,role,lane)
    SELECT p.id,r.role,n FROM projects p CROSS JOIN (VALUES ('PLN'),('DEV'),('REV')) r(role)
    CROSS JOIN LATERAL generate_series(1,team_size(p.mode,r.role)) n
    WHERE p.id=project
    ON CONFLICT (project_id,role,lane) DO UPDATE SET state='open' WHERE project_seats.state<>'open';
    UPDATE project_seats s SET state='draining' FROM projects p
    WHERE p.id=s.project_id AND s.project_id=project AND s.state='open'
      AND s.lane>team_size(p.mode,s.role);
    PERFORM close_drained_seats(project);
END $$;

SELECT resize_team(id) FROM projects;

CREATE FUNCTION team_roster() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM resize_team(NEW.id);
    RETURN NULL;
END $$;
CREATE TRIGGER team_roster AFTER INSERT OR UPDATE OF mode ON projects
    FOR EACH ROW EXECUTE FUNCTION team_roster();

-- A finished turn releases its seat: a draining seat closes here.
CREATE FUNCTION release_seats() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM close_drained_seats(c.project_id) FROM conversations c WHERE c.id=NEW.conversation_id;
    RETURN NULL;
END $$;
CREATE TRIGGER release_seats AFTER UPDATE OF status ON runs
    FOR EACH ROW WHEN (OLD.status IN ('queued','running') AND NEW.status NOT IN ('queued','running'))
    EXECUTE FUNCTION release_seats();

-- The seat a chat's next turn takes: a free open seat of its role, the one
-- it had before when that is free, else the lowest. With every seat busy the
-- turn still queues, on its previous or the lowest open seat.
CREATE FUNCTION choose_seat(conversation uuid) RETURNS integer LANGUAGE sql STABLE AS $$
    SELECT s.lane FROM conversations c
    JOIN project_seats s ON s.project_id=c.project_id AND s.role=c.role AND s.state='open'
    WHERE c.id=conversation
    ORDER BY EXISTS (SELECT FROM seat_work w WHERE w.project_id=s.project_id AND w.role=s.role
                     AND w.lane=s.lane AND w.conversation_id<>c.id),
             s.lane IS DISTINCT FROM c.lane, s.lane
    LIMIT 1
$$;

-- Job follow-ups of a sprint need a team, as before.
CREATE OR REPLACE VIEW eligible_job_follow_ups AS
    SELECT r.id,r.machine_id,c.project_id
    FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
    JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
    WHERE r.job_wake='pending' AND r.wake_on_jobs AND NOT r.cancel_requested
      AND r.answer<>'' AND r.status IN ('verified','complete','failed')
      AND p.machine_id=r.machine_id AND p.environment_revision=r.environment_revision
      AND (r.kind<>'sprint' OR p.mode<>'solo')
      AND r.id=(SELECT id FROM runs WHERE conversation_id=c.id ORDER BY created_at DESC,id DESC LIMIT 1)
      AND EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id)
      AND NOT EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id
          AND (j.cancel_requested OR j.state IN ('lost','cancelled')));

-- The roster a person sees: seats that are open or draining, and whether a
-- turn is on each.
CREATE FUNCTION team_seats(project uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT coalesce(jsonb_agg(jsonb_build_object('role',s.role,'lane',s.lane,'state',s.state,
        'busy',EXISTS (SELECT FROM seat_work w WHERE w.project_id=s.project_id AND w.role=s.role AND w.lane=s.lane))
        ORDER BY array_position(ARRAY['PLN','DEV','REV'],s.role),s.lane),'[]')
    FROM project_seats s WHERE s.project_id=project AND s.state<>'closed'
$$;
