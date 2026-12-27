-- Save the original membership even before a release enters the guest queue.
-- An existing waiter already carries its own (possibly revoked) grant.
ALTER TABLE releases ADD COLUMN grant_id uuid;
UPDATE releases v SET grant_id=coalesce(
    (SELECT q.grant_id FROM box_queue q WHERE q.release_id=v.id AND q.finished_at IS NULL),
    (SELECT m.grant_id FROM members m WHERE m.project_id=v.project_id AND m.login=v.login));

ALTER TABLE box_queue
    ADD COLUMN arch text,
    ADD COLUMN user_namespaces boolean NOT NULL DEFAULT false;

-- A known incompatible CPU is not a turn for this job. An uninspected
-- machine may be reserved for a host check, never for a speculative upload.
CREATE OR REPLACE VIEW box_matches AS
    SELECT q.id AS queue_id,p.machine_id,
        CASE WHEN p.reset='snapshots' THEN
            CASE WHEN i.id IS NOT NULL AND q.image IS DISTINCT FROM 'fresh' THEN 'ready' ELSE 'fresh' END
        END AS image,
        p.capabilities @> q.capabilities AS equipped,
        p.online OR p.reset='snapshots' AS reachable
    FROM box_queue q JOIN box_pool p ON q.machine_id IS NULL OR p.machine_id=q.machine_id
    JOIN test_boxes b ON b.machine_id=p.machine_id
    LEFT JOIN box_current_ready i ON i.machine_id=p.machine_id AND i.project_id=q.project_id
    WHERE q.status IN ('waiting','blocked') AND p.live AND NOT p.paused
        AND (q.platform IS NULL OR p.platform=q.platform)
        AND (q.arch IS NULL OR b.os ? ('arch=' || q.arch)
            OR NOT EXISTS(SELECT FROM jsonb_array_elements_text(nullif(b.os,'null')) item
                          WHERE item LIKE 'arch=%' AND item <> 'arch='))
        AND (q.image IS NULL OR p.reset='snapshots')
        AND (q.image IS DISTINCT FROM 'ready' OR i.id IS NOT NULL);
