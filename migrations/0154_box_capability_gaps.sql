-- A clean guest may lack a particular request's executable or sandbox.
-- Keep the observation with that request. A different project can still
-- borrow this machine, and this request can immediately try another one.
CREATE TABLE box_capability_gaps (
    queue_id uuid NOT NULL REFERENCES box_queue ON DELETE CASCADE,
    machine_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE,
    revision bigint NOT NULL,
    image_id uuid,
    tool text NOT NULL,
    recheck_at timestamptz NOT NULL DEFAULT (now()+interval '5 minutes'),
    PRIMARY KEY (queue_id,machine_id)
);

-- A rolling box can change outside Subfloor. Bound repeat observations,
-- including across a restart. Never repeatedly boot an unchanged image.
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
    LEFT JOIN box_images f ON f.machine_id=p.machine_id AND f.kind='fresh' AND f.state='current'
    WHERE q.status IN ('waiting','blocked') AND p.live AND NOT p.paused
        AND (q.platform IS NULL OR p.platform=q.platform)
        AND (q.arch IS NULL OR b.os ? ('arch=' || q.arch)
            OR NOT EXISTS(SELECT FROM jsonb_array_elements_text(nullif(b.os,'null')) item
                          WHERE item LIKE 'arch=%' AND item <> 'arch='))
        AND (q.image IS NULL OR p.reset='snapshots')
        AND (q.image IS DISTINCT FROM 'ready' OR i.id IS NOT NULL)
        AND NOT EXISTS(SELECT FROM box_capability_gaps g
            WHERE g.queue_id=q.id AND g.machine_id=p.machine_id AND g.revision=b.revision
              AND CASE WHEN p.reset='rolling' THEN g.recheck_at>statement_timestamp()
                       ELSE g.image_id IS NOT DISTINCT FROM
                            CASE WHEN i.id IS NOT NULL AND q.image IS DISTINCT FROM 'fresh' THEN i.id ELSE f.id END END);

-- Only ask for help if there is no remaining match, even a busy one.
-- One owner item on the last candidate covers repeated reports. Cancelling
-- the batch, satisfying it elsewhere or finding an alternative clears it.
CREATE VIEW box_capability_blocks AS
    SELECT DISTINCT g.machine_id,g.tool
    FROM box_queue q JOIN box_capability_gaps g ON g.queue_id=q.id AND g.machine_id=q.last_machine
    JOIN box_pool p ON p.machine_id=g.machine_id
    WHERE q.status='blocked' AND p.live AND NOT p.paused AND p.state='idle'
      AND NOT EXISTS(SELECT FROM box_matches m WHERE m.queue_id=q.id);
