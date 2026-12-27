-- Include aliases and pre-upgrade boxes not yet seen by discovery.
CREATE VIEW pooled_machines AS
    SELECT machine_id AS id FROM test_boxes
    UNION SELECT machine_id FROM box_aliases;

-- A project environment is a dev target, never a test-box access grant.
-- Keep saved settings in place, including the active target required by
-- active_assignment. A former target is dormant until the project
-- explicitly chooses to keep its own dev checks here.
ALTER TABLE project_environments ADD COLUMN dev_checks boolean NOT NULL DEFAULT false;
CREATE VIEW dev_environments AS
    SELECT e.* FROM project_environments e
    WHERE e.dev_checks
       OR NOT EXISTS (SELECT FROM pooled_machines b WHERE b.id=e.machine_id)
       OR EXISTS (SELECT FROM projects p WHERE p.id=e.project_id AND p.machine_id=e.machine_id);
