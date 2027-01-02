-- A run owns its checkout until it ends or stops sending heartbeats.
UPDATE box_leases SET until='infinity' WHERE run_id IS NOT NULL;
UPDATE box_leases SET phase='held' WHERE phase='cleanup';
ALTER TABLE box_leases DROP CONSTRAINT box_leases_phase_check,
    ADD CONSTRAINT box_leases_phase_check CHECK (phase IN ('preparing','held','releasing'));
ALTER TABLE box_queue ALTER COLUMN minutes SET DEFAULT 60;

CREATE OR REPLACE VIEW box_pool AS
    SELECT p.machine_id,p.name,p.platform,p.reset,p.state,
        p.paused AND NOT EXISTS(SELECT FROM box_leases l
            WHERE l.machine_id=p.machine_id AND l.holder_kind='run'
              AND l.phase='held' AND l.heartbeat_until>statement_timestamp()) AS paused,
        p.live,p.online,p.capabilities
    FROM box_admission p;
