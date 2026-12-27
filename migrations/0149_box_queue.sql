-- The queue row is the batch, not a reservation on a guessed machine.
-- Existing waiters keep the machine and image they were promised.
ALTER TABLE box_queue
    ALTER COLUMN machine_id DROP NOT NULL,
    DROP CONSTRAINT box_queue_run_id_key,
    DROP CONSTRAINT box_queue_release_id_key,
    ADD COLUMN grant_id uuid,
    ADD COLUMN environment_revision bigint,
    ADD COLUMN platform text,
    ADD COLUMN capabilities text[] NOT NULL DEFAULT '{}',
    ADD COLUMN status text NOT NULL DEFAULT 'waiting'
        CHECK (status IN ('waiting','blocked','preparing','held','finished','cancelled')),
    ADD COLUMN last_machine uuid REFERENCES dev_machines ON DELETE SET NULL,
    ADD COLUMN problem text,
    ADD COLUMN finished_at timestamptz;
CREATE UNIQUE INDEX box_run_batch ON box_queue(run_id) WHERE finished_at IS NULL;
CREATE UNIQUE INDEX box_release_batch ON box_queue(release_id) WHERE finished_at IS NULL;
CREATE UNIQUE INDEX box_run_request ON box_queue(run_id,request_key);
CREATE INDEX box_waiters ON box_queue(lane,created_at,id) WHERE status IN ('waiting','blocked');
CREATE INDEX box_previous ON box_queue(last_machine,project_id,finished_at DESC);
ALTER TABLE box_leases
    ADD COLUMN request_id uuid UNIQUE REFERENCES box_queue ON DELETE SET NULL,
    ADD COLUMN grant_id uuid,
    ADD COLUMN environment_revision bigint;
UPDATE box_queue q SET grant_id=m.grant_id,environment_revision=p.environment_revision
    FROM projects p JOIN members m ON m.project_id=p.id
    WHERE q.project_id=p.id AND q.login=m.login;
UPDATE box_leases l SET grant_id=m.grant_id,environment_revision=p.environment_revision
    FROM projects p JOIN members m ON m.project_id=p.id
    WHERE l.project_id=p.id AND l.login=m.login;

-- A restart may requeue the same caller. Never treat re-invitation or
-- changed project settings as authority to continue a previous request.
CREATE FUNCTION box_authorized(pid uuid, actor text, caller_role text, run uuid,
    release uuid, membership uuid, settings bigint, waiting boolean)
RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM members a JOIN projects p ON p.id=a.project_id
        WHERE a.project_id=pid AND a.login=actor
        AND (membership IS NULL OR a.grant_id=membership)
        AND (settings IS NULL OR p.environment_revision=settings))
    AND (EXISTS(SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id
        WHERE r.id=run AND c.project_id=pid AND c.owner_login=actor AND c.role=caller_role
        AND c.role IN ('DEV','REV','PLN','ADM') AND r.kind IN ('ask','build','sprint')
        AND (r.status='running' OR waiting AND r.status='queued') AND NOT r.cancel_requested)
    OR EXISTS(SELECT FROM releases v WHERE v.id=release AND v.project_id=pid
        AND v.login=actor AND (v.status='running' OR waiting AND v.status='waiting') AND NOT v.cancel_requested))
$$;

-- This is an observation for scheduling, not authority to execute. The
-- transport verifies the live peer again for each operation.
CREATE VIEW box_pool AS
    SELECT b.machine_id,m.name,b.platform,b.reset,b.state,
        s.paused OR EXISTS(SELECT FROM box_aliases a JOIN machine_maintenance z USING(machine_id)
            WHERE a.box_id=b.machine_id AND z.paused) AS paused,b.live,b.online,
        ARRAY(SELECT substr(tool,6) FROM jsonb_array_elements_text(nullif(b.os,'null')) tool
            WHERE tool LIKE 'tool=%') AS capabilities
    FROM test_boxes b JOIN dev_machines m ON m.id=b.machine_id
    JOIN machine_maintenance s USING(machine_id)
    WHERE m.kind='tailscale';

-- Unknown or missing tools are checked under reservation. Prefer an
-- already suitable guest, but let setup own a genuine capability gap.
CREATE VIEW box_matches AS
    SELECT q.id AS queue_id,p.machine_id,
        CASE WHEN p.reset='snapshots' THEN
            CASE WHEN i.id IS NOT NULL AND q.image IS DISTINCT FROM 'fresh' THEN 'ready' ELSE 'fresh' END
        END AS image,
        p.capabilities @> q.capabilities AS equipped,
        p.online OR p.reset='snapshots' AS reachable
    FROM box_queue q JOIN box_pool p ON q.machine_id IS NULL OR p.machine_id=q.machine_id
    LEFT JOIN box_current_ready i ON i.machine_id=p.machine_id AND i.project_id=q.project_id
    WHERE q.status IN ('waiting','blocked') AND p.live AND NOT p.paused
        AND (q.platform IS NULL OR p.platform=q.platform)
        AND (q.image IS NULL OR p.reset='snapshots')
        AND (q.image IS DISTINCT FROM 'ready' OR i.id IS NOT NULL);

-- A waiting goal must not itself block maintenance or setup.
CREATE OR REPLACE VIEW machine_work AS
    SELECT r.machine_id,c.project_id,r.status
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status IN ('queued','running') AND r.kind IN ('build','sprint')
    UNION ALL SELECT machine_id,project_id,'follow_up' FROM eligible_job_follow_ups
    UNION ALL SELECT machine_id,project_id,status FROM acceptance_checks WHERE status IN ('queued','running')
    UNION ALL SELECT machine_id,setup_project,'running' FROM machine_maintenance WHERE setup_until>statement_timestamp()
    UNION ALL SELECT machine_id,project_id,'running' FROM box_leases;

-- One receipt per attempted release action. Survives return of the lease.
CREATE TABLE box_release_actions (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    release_id uuid NOT NULL REFERENCES releases ON DELETE CASCADE,
    lease_id uuid NOT NULL,
    machine_id uuid NOT NULL,
    action text NOT NULL,
    state text NOT NULL DEFAULT 'started'
        CHECK (state IN ('started','refused','exited','timed_out','uncertain')),
    code integer,
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);
CREATE INDEX box_release_history ON box_release_actions(release_id,id);
INSERT INTO box_release_actions(release_id,lease_id,machine_id,action,state)
    SELECT release_id,id,machine_id,'interrupted','uncertain' FROM box_leases
    WHERE release_id IS NOT NULL AND uncertain;

-- Keep the existing priority lanes. A project which just used the
-- machine yields to other projects already waiting when it returned it.
CREATE VIEW box_turns AS
    SELECT m.*,row_number() OVER (PARTITION BY m.machine_id ORDER BY
        EXISTS(SELECT FROM box_queue previous
            JOIN box_matches waiting ON waiting.machine_id=previous.last_machine
            JOIN box_queue other ON other.id=waiting.queue_id
            WHERE previous.last_machine=m.machine_id AND previous.project_id=q.project_id
              AND previous.status='finished' AND other.project_id<>q.project_id
              AND other.created_at<=previous.finished_at AND other.created_at<q.created_at),
        q.lane,q.created_at,q.id) AS position
    FROM box_matches m JOIN box_queue q ON q.id=m.queue_id
    WHERE box_authorized(q.project_id,q.login,q.role,q.run_id,q.release_id,q.grant_id,q.environment_revision,false);
