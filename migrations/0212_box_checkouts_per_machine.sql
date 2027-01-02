ALTER TABLE box_leases DROP CONSTRAINT box_leases_run_id_key;
CREATE INDEX box_leases_run ON box_leases(run_id);
DROP INDEX box_run_batch;
CREATE UNIQUE INDEX box_run_named_batch ON box_queue(run_id,machine_id)
    WHERE finished_at IS NULL AND machine_id IS NOT NULL;
CREATE UNIQUE INDEX box_run_flexible_batch ON box_queue(run_id,image,platform,capabilities)
    NULLS NOT DISTINCT WHERE finished_at IS NULL AND run_id IS NOT NULL AND machine_id IS NULL;
