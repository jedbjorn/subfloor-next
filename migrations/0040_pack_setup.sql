-- v1 describes the original six packs. Freeze existing assignments and
-- queued work at their original behavior. Empty year keeps runner selection.
ALTER TABLE project_environments
    ADD COLUMN pack_versions jsonb NOT NULL DEFAULT '{}',
    ADD COLUMN revit_year text NOT NULL DEFAULT '' CHECK (revit_year='' OR
        (revit_year ~ '^20[0-9]{2}$' AND 'revit'=ANY(packs)));
ALTER TABLE runs
    ADD COLUMN pack_versions jsonb NOT NULL DEFAULT '{}',
    ADD COLUMN revit_year text NOT NULL DEFAULT '';
UPDATE project_environments SET pack_versions=(SELECT jsonb_object_agg(id,1) FROM unnest(packs) id)
WHERE cardinality(packs)>0;
UPDATE runs SET pack_versions=(SELECT jsonb_object_agg(id,1) FROM unnest(packs) id)
WHERE cardinality(packs)>0;

-- One latest receipt per machine and setup variant. Never include a
-- project's name, commands, operator or files in shared evidence.
CREATE TABLE pack_tests (
    machine_id uuid NOT NULL REFERENCES dev_machines ON DELETE CASCADE,
    pack text NOT NULL,
    revit_year text NOT NULL,
    checked_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    invalidated boolean NOT NULL DEFAULT false,
    receipt jsonb NOT NULL,
    PRIMARY KEY (machine_id,pack,revit_year)
);

CREATE VIEW setup_inventory AS
SELECT m.id,m.checked_at BETWEEN statement_timestamp()-interval '5 minutes' AND statement_timestamp() AS fresh,
    (SELECT jsonb_object_agg(t.pack||t.revit_year,jsonb_build_object(
        'current',NOT t.invalidated AND t.checked_at BETWEEN statement_timestamp()-interval '5 minutes' AND statement_timestamp(),
        'test',t.receipt||jsonb_build_object('checked_at',t.checked_at)))
     FROM pack_tests t WHERE t.machine_id=m.id) AS tests
FROM dev_machines m;

-- The maintenance row serializes starts with Builds, Sprints and acceptance.
-- Release immediately on completion. A bounded lease covers a lost client,
-- server crash or interrupted runner without keeping a transaction open.
ALTER TABLE machine_maintenance
    ADD COLUMN setup_until timestamptz NOT NULL DEFAULT '-infinity',
    ADD COLUMN setup_project uuid,
    ADD COLUMN setup_id uuid;
CREATE OR REPLACE VIEW machine_work AS
    SELECT r.machine_id,c.project_id,r.status
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status IN ('queued','running') AND r.kind IN ('build','sprint')
    UNION ALL SELECT machine_id,project_id,'follow_up' FROM eligible_job_follow_ups
    UNION ALL SELECT machine_id,project_id,status FROM acceptance_checks WHERE status IN ('queued','running')
    UNION ALL SELECT machine_id,setup_project,'running' FROM machine_maintenance WHERE setup_until>statement_timestamp();

-- Include the selected versions and year in future integration receipts.
-- Preserve the exact comparison for projects with no enabled packs.
CREATE OR REPLACE VIEW acceptance_sources AS
SELECT r.id AS run_id,c.owner_login AS login,p.id AS project_id,p.path,p.machine_id,
       r.delivery->>'maintenance_base' IS NOT NULL AS maintenance,s.paused,d.kind='local' OR d.runner<>'' AS paired,
       git_handoff(r,p.id,true) AS approved,
       jsonb_build_object(
           'base',r.delivery#>>'{rounds,-1,base}','tree',r.delivery#>>'{rounds,-1,tree}',
           'approval',encode(r.review_fingerprint,'hex'),'grant',m.grant_id,'role',m.role,
           'path',p.path,'pause_revision',s.pause_revision,
           'target',jsonb_build_object('id',d.id,'kind',d.kind,'platform',d.platform,'name',d.name,
               'revision',p.environment_revision,'machine_revision',d.revision,'settings_revision',e.revision,
               'verify',e.verify,'live_drive',e.live_drive,'packs',e.packs)
                || CASE WHEN cardinality(e.packs)>0 THEN jsonb_build_object('pack_versions',e.pack_versions,
                    'revit_year',e.revit_year) ELSE '{}'::jsonb END,
           'github',jsonb_build_object('repository',coalesce(g.repository,''),'ci',coalesce(g.ci,'off'),
               'required',coalesce(g.required,'[]'),'revision',coalesce(g.revision,0),
               'number',h.receipt->'number','head',h.receipt->'head'),
           'receipt',encode(sha256(convert_to(h.receipt::text,'UTF8')),'hex')
       ) AS source
FROM runs r JOIN conversations c ON r.conversation_id=c.id
JOIN projects p ON p.id=c.project_id
JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
JOIN project_environments e ON e.project_id=p.id AND e.machine_id=p.machine_id
JOIN dev_machines d ON d.id=p.machine_id
JOIN machine_maintenance s ON s.machine_id=d.id
LEFT JOIN github_projects g ON g.project_id=p.id
LEFT JOIN github_receipts h ON h.run_id=r.id AND h.project_id=p.id AND h.login=m.login
    AND h.fingerprint=r.review_fingerprint
WHERE r.kind IN ('build','sprint') AND (r.kind='build' OR r.delivery->>'stage'='concluded')
    AND (p.dev,p.verify,p.live_drive)=(d.name,e.verify,e.live_drive);

-- Refresh the view's snapshot of runs.* so forecasts can match exact settings.
CREATE OR REPLACE VIEW timed_deliveries AS
    SELECT r.* FROM runs r
    WHERE r.kind IN ('build','sprint') AND r.job_parent IS NULL AND r.job_wake='off'
      AND NOT r.cancel_requested AND NOT r.interrupted
      AND r.started_at >= r.created_at AND r.finished_at > r.started_at
      AND r.finished_at <= statement_timestamp()
      AND ((r.status='complete' AND r.kind='build' AND r.verify='' AND r.delivery IS NULL)
        OR (r.status='verified' AND r.verify<>'' AND
           (r.delivery IS NULL OR r.delivery->>'stage'=CASE WHEN r.delivery->>'planner' IS NULL
                THEN 'approved' ELSE 'concluded' END)));

-- Keep the original approval fingerprint for unpinned v1 checkouts. New
-- bindings must also match the versions and Autodesk year that were reviewed.
CREATE OR REPLACE FUNCTION reviewed_version(r runs) RETURNS bytea LANGUAGE sql STABLE AS $$
    SELECT sha256(convert_to(jsonb_build_array(
        r.id,c.id,c.project_id,c.owner_login,r.kind,extract(epoch FROM r.finished_at),
        r.machine_id,r.environment_revision,r.dev,
        CASE WHEN r.revit_year='' AND r.pack_versions=coalesce((SELECT jsonb_object_agg(id,1) FROM unnest(r.packs) id),'{}')
             THEN to_jsonb(r.packs) ELSE jsonb_build_array(r.packs,r.pack_versions,r.revit_year) END,
        r.verify,r.verification,r.delivery,
        encode(sha256(convert_to(r.diff,'UTF8')),'hex')
    )::text,'UTF8'))
    FROM conversations c WHERE c.id=r.conversation_id
$$;
