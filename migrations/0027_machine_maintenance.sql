-- Launches share this lock until the request and its run commit together.
-- Keep it separate from connection edits, which also lock attached projects.
CREATE TABLE machine_maintenance (
    machine_id uuid PRIMARY KEY REFERENCES dev_machines ON DELETE CASCADE,
    paused boolean NOT NULL DEFAULT false,
    pause_note text NOT NULL DEFAULT '' CHECK (length(pause_note) <= 200 AND (paused OR pause_note='')),
    pause_revision bigint NOT NULL DEFAULT 1
);
INSERT INTO machine_maintenance(machine_id) SELECT id FROM dev_machines;

-- Both the worker and the inventory use this rule. Each finished assignment
-- can authorize one continuation, even when it started several jobs.
CREATE VIEW eligible_job_follow_ups AS
    SELECT r.id,r.machine_id,c.project_id
    FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
    JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
    WHERE r.job_wake='pending' AND r.wake_on_jobs AND NOT r.cancel_requested
      AND r.answer<>'' AND r.status IN ('verified','complete','failed')
      AND p.machine_id=r.machine_id AND p.environment_revision=r.environment_revision
      AND (r.kind<>'sprint' OR p.mode='team')
      AND r.id=(SELECT id FROM runs WHERE conversation_id=c.id ORDER BY created_at DESC,id DESC LIMIT 1)
      AND EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id)
      AND NOT EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id
          AND (j.cancel_requested OR j.state IN ('lost','cancelled')));

CREATE INDEX active_dev_work ON runs(machine_id,conversation_id,status)
    WHERE status IN ('queued','running') AND kind IN ('build','sprint');

-- Work stays with the machine chosen at submission, including after detach.
CREATE VIEW machine_work AS
    SELECT r.machine_id,c.project_id,r.status
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status IN ('queued','running') AND r.kind IN ('build','sprint')
    UNION ALL
    SELECT machine_id,project_id,'follow_up' FROM eligible_job_follow_ups;
