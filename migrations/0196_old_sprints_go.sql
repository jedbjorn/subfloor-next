-- Sprints from before the sprint branch (0117) no longer run: their record
-- has no "flow". Finished ones stay as they are. One that was still open with
-- a pull request per unit is cancelled as "Cancel" does it: what is merged
-- stays, and an approved unit's pull request can still be merged. Blocked
-- work is open only while it waits for a limit or after its review rounds.
WITH old AS (
    SELECT id FROM runs WHERE kind='sprint' AND status IN ('queued','running','blocked') AND NOT cancel_requested
        AND (status<>'blocked' OR resume_at IS NOT NULL OR delivery->>'stage' IN ('limited','escalated'))
        AND delivery->>'parallel'='true' AND delivery->'flow' IS NULL
), closed AS (
    UPDATE standstills SET state='closed' WHERE state='open'
        AND subject IN (SELECT id FROM old UNION ALL SELECT r.id FROM runs r JOIN old ON r.sprint_run=old.id)
)
UPDATE runs SET cancel_requested=true,status='cancelled',finished_at=now(),question=NULL,resume_at=NULL,
    progress='Stopped by an update: a sprint with a pull request per unit no longer runs. What is merged stays. Start a new sprint for the rest.'
WHERE id IN (SELECT id FROM old);

-- Open work that had one checkout goes on in it, and ends as work does now:
-- merged first, then concluded.
UPDATE runs SET delivery=delivery||'{"flow":2}'
WHERE status<>'verified' AND delivery->'flow' IS NULL AND delivery->'part' IS NULL
    AND delivery->>'parallel' IS DISTINCT FROM 'true'
    AND (delivery->>'planner' IS NOT NULL OR delivery->>'agreed'='true');

-- Only a unit with a pull request of its own was compared with the default branch.
DROP FUNCTION base_moved(work_items);
DROP FUNCTION sibling_merged(work_items);
ALTER TABLE work_items DROP COLUMN seen_at;
