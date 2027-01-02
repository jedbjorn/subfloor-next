-- One statement snapshot, including the transition from pending to queued.
WITH work AS (
    SELECT machine_id,project_id,
           count(*) FILTER (WHERE status='running') AS in_flight,
           count(*) FILTER (WHERE status='queued') AS queued,
           count(*) FILTER (WHERE status='follow_up') AS follow_ups
    FROM machine_work GROUP BY machine_id,project_id
), assignments AS (
    SELECT coalesce(e.machine_id,w.machine_id) AS machine_id,p.id,p.name,
           p.machine_id=e.machine_id AND e.machine_id IS NOT NULL AS active,
           e.machine_id IS NOT NULL AS attached,coalesce(e.packs,'{}') AS packs,
           coalesce(e.pack_versions,'{}') AS pack_versions,coalesce(e.revit_year,'') AS revit_year,
           coalesce(w.in_flight,0) AS in_flight,coalesce(w.queued,0) AS queued,
           coalesce(w.follow_ups,0) AS follow_ups
    FROM dev_environments e FULL JOIN work w USING (machine_id,project_id)
    JOIN projects p ON p.id=coalesce(e.project_id,w.project_id)
), totals AS (
    SELECT machine_id,count(*) FILTER (WHERE active) AS selected,
           sum(in_flight) AS in_flight,sum(queued) AS queued,sum(follow_ups) AS follow_ups,
           jsonb_agg(to_jsonb(a)-'machine_id' ORDER BY lower(name),id) AS projects
    FROM assignments a GROUP BY machine_id
), candidates AS (
    SELECT r.project_id,m.id,m.name,
           CASE WHEN m.checked_at BETWEEN statement_timestamp()-interval '5 minutes' AND statement_timestamp()
                  AND m.observation @> '{"available":true,"runner":true}'
                  AND jsonb_typeof(m.observation->'tools')='array'
               THEN ARRAY(SELECT pack FROM unnest(r.packs) pack WHERE NOT (m.observation->'tools' ? pack)
                   OR (m.observation->'legacy' IS DISTINCT FROM 'true'::jsonb AND m.observation ? 'pack_versions'
                   AND m.observation->'pack_versions'->pack IS DISTINCT FROM
                       (SELECT p->'version' FROM jsonb_array_elements($1::jsonb) p WHERE p->>'id'=pack)))
           END AS missing,
           NOT s.paused AND coalesce(t.in_flight+t.queued+t.follow_ups,0)=0 AS idle
    FROM machine_request_details r
    JOIN dev_machines m ON m.kind<>'local' AND m.platform=r.platform
    JOIN machine_maintenance s ON s.machine_id=m.id
    LEFT JOIN totals t ON t.machine_id=m.id
    WHERE r.status='pending' AND m.forgotten_at IS NULL AND NOT EXISTS (SELECT FROM pooled_machines b WHERE b.id=m.id)
      AND NOT EXISTS (
        SELECT FROM dev_environments e WHERE e.project_id=r.project_id AND e.machine_id=m.id)
), matches AS (
    SELECT project_id,jsonb_agg(jsonb_build_object(
        'id',id,'missing',missing,'recommended',idle AND coalesce(cardinality(missing)=0,false))
        ORDER BY lower(name),id) AS choices
    FROM candidates GROUP BY project_id
), pending AS (
    SELECT jsonb_agg(r.request || jsonb_build_object('matches',coalesce(m.choices,'[]'))
                     ORDER BY r.requested_at,r.project_id) AS requests
    FROM machine_request_details r LEFT JOIN matches m USING (project_id)
    WHERE r.status='pending'
)
SELECT jsonb_build_object('as_of',statement_timestamp(),
    'requests',(SELECT coalesce(requests,'[]') FROM pending),'machines',jsonb_agg(
    (to_jsonb(m) - 'forgotten_at') || jsonb_build_object('paused',s.paused,'pause_revision',s.pause_revision,
        'pooled',EXISTS(SELECT FROM pooled_machines WHERE id=m.id),
        'pause_note',s.pause_note,'inventory',to_jsonb(i),
        'selected',coalesce(t.selected,0),'in_flight',coalesce(t.in_flight,0),
        'queued',coalesce(t.queued,0),'follow_ups',coalesce(t.follow_ups,0),
        'projects',coalesce(t.projects,'[]'))
    ORDER BY m.kind<>'local',lower(m.name)))
FROM dev_machines m JOIN machine_maintenance s ON s.machine_id=m.id
JOIN setup_inventory i ON i.id=m.id LEFT JOIN totals t ON t.machine_id=m.id
WHERE m.forgotten_at IS NULL
