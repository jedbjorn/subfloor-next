-- An access failure belongs to the waiting request, not the box.
UPDATE test_boxes b SET state='idle', look=NULL, revision=revision+1, start_after=now()
    WHERE b.state='needs_look' AND b.operation IS NULL
      AND (b.look->>'reason'='access'
           OR b.look->>'operation'='start' AND b.look->>'reason' IN ('no_answer','not_let_in','no_client'))
      AND NOT EXISTS (SELECT FROM box_leases l WHERE l.machine_id=b.machine_id);

-- Keep a way to correct a first guessed account while a request waits.
CREATE OR REPLACE VIEW box_first_login AS
    SELECT b.machine_id,b.revision FROM test_boxes b
    WHERE b.live AND b.reset='rolling' AND b.state='idle'
      AND b.reference IS NULL AND b.operation IS NULL
      AND EXISTS(SELECT FROM box_queue q JOIN box_capability_gaps g ON g.queue_id=q.id
                 WHERE g.machine_id=b.machine_id AND q.finished_at IS NULL
                   AND g.cause LIKE 'The test box refused the connection.%')
      AND NOT EXISTS(SELECT FROM box_leases l WHERE l.machine_id=b.machine_id)
      AND NOT EXISTS(SELECT FROM box_events e WHERE e.machine_id=b.machine_id AND e.kind='taken');

CREATE OR REPLACE VIEW box_features AS
    SELECT p.*, CASE WHEN d.observation->'hardware'->>'os' IS NOT NULL
            THEN d.observation->'hardware'
            WHEN jsonb_typeof(b.reference->'hardware')='array'
            THEN (SELECT jsonb_strip_nulls(jsonb_build_object(
                'os', max(substr(item,4)) FILTER (WHERE item LIKE 'os=%'),
                'memory_bytes', max(substr(item,14)::bigint) FILTER (WHERE item ~ '^memory_bytes=[0-9]{1,18}$')
            )) FROM jsonb_array_elements_text(b.reference->'hardware') AS item)
            ELSE d.observation->'hardware' END AS hardware,
        p.capabilities
        || ARRAY(SELECT jsonb_array_elements_text(coalesce(nullif(d.observation->'executables','null'),'[]')))
        || ARRAY(SELECT jsonb_array_elements_text(coalesce(nullif(d.observation->'tools','null'),'[]')))
        || ARRAY(SELECT 'revit-' || jsonb_array_elements_text(coalesce(nullif(d.observation->'revit_years','null'),'[]')))
        || CASE WHEN d.observation @> '{"hardware":{"graphics":[{"dedicated":true}]}}'
                THEN ARRAY['dedicated-gpu'] ELSE '{}' END
        || ARRAY(SELECT regexp_replace(lower(card->>'name'),'[^a-z0-9]+','-','g')
                 FROM jsonb_array_elements(coalesce(nullif(d.observation->'hardware'->'graphics','null'),'[]')) card)
        AS features
    FROM box_admission p JOIN dev_machines d ON d.id=p.machine_id
    JOIN test_boxes b ON b.machine_id=p.machine_id;
