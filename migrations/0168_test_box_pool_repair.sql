-- A rolling loan takes a new baseline before handing over the box. Clear
-- old changes-only findings without accepting any recorded credentials.
WITH accepted AS (
    UPDATE test_boxes b SET state='idle',look=NULL,revision=revision+1,
        cleanup=jsonb_build_object('result','accepted','at',extract(epoch FROM now())::bigint,'migration',168)
    WHERE b.reset='rolling' AND b.state='needs_look' AND b.look->>'reason'='changes'
      AND coalesce(b.look->'credentials','[]'::jsonb)='[]'::jsonb AND b.operation IS NULL
      AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
    RETURNING b.machine_id
)
INSERT INTO box_events(machine_id,kind,detail)
    SELECT machine_id,'accepted','{"migration":168}'::jsonb FROM accepted;

-- Drop unusable rolling box records and their dependents. Keep the dev machine
-- and its assignments. Live inventory can rediscover a device still tagged for tests.
DELETE FROM test_boxes b
WHERE b.reset='rolling' AND b.reference IS NULL AND b.state='needs_look' AND b.look->>'reason'='access'
  AND b.operation IS NULL
  AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
  AND NOT EXISTS(SELECT FROM box_repairs r WHERE r.machine_id=b.machine_id
                 AND r.outcome IN ('started','uncertain','timed_out'))
  AND NOT EXISTS(SELECT FROM box_events e WHERE e.machine_id=b.machine_id AND e.kind='taken');
