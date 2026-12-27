-- Discovery guesses the account before the first SSH connection. A wrong
-- guess must be correctable even when a project is already waiting.
-- Never use an account change to clear a loan, cleanup or uncertain action.
CREATE VIEW box_first_login AS
    SELECT b.machine_id, b.revision
    FROM test_boxes b JOIN box_repairs r USING (machine_id,revision)
    WHERE b.live AND b.reset='rolling' AND b.state='needs_look'
      AND b.reference IS NULL AND b.operation IS NULL
      AND b.look->>'reason' IN ('access','setup') AND b.look->>'login_refused'='true'
      AND b.look->>'repair'='blocked' AND b.look->>'ending' IS NULL
      AND NOT b.look ? 'devops' AND r.outcome IS NULL
      AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
      AND NOT EXISTS(SELECT FROM box_events e WHERE e.machine_id=b.machine_id AND e.kind='taken');
