CREATE OR REPLACE VIEW box_matches AS
    WITH features AS MATERIALIZED (
        SELECT p.*, p.features ||
            CASE WHEN NOT p.features @> ARRAY['dedicated-gpu'] AND
                (coalesce(jsonb_array_length(nullif(p.hardware->'graphics','null')),0)=0
                 OR p.hardware @> '{"graphics":[{"dedicated":null}]}')
            THEN ARRAY['dedicated-gpu'] ELSE '{}' END AS possible_features
        FROM box_features p
    )
    SELECT q.id AS queue_id,p.machine_id,
        CASE WHEN p.reset='snapshots' THEN
            CASE WHEN i.id IS NOT NULL AND q.image IS DISTINCT FROM 'fresh' THEN 'ready' ELSE 'fresh' END
        END AS image,
        p.features @> q.capabilities AS equipped,
        p.online OR p.reset='snapshots' AS reachable
    FROM box_queue q JOIN features p ON q.machine_id IS NULL OR p.machine_id=q.machine_id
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
        AND (q.release_id IS NOT NULL OR p.possible_features @> q.capabilities)
        AND NOT EXISTS(SELECT FROM box_capability_gaps g
            WHERE g.queue_id=q.id AND g.machine_id=p.machine_id AND g.revision=b.revision
              AND CASE WHEN p.reset='rolling' THEN g.recheck_at>statement_timestamp()
                       ELSE g.image_id IS NOT DISTINCT FROM
                            CASE WHEN i.id IS NOT NULL AND q.image IS DISTINCT FROM 'fresh' THEN i.id ELSE f.id END END);
