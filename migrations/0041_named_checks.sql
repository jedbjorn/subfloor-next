-- Keep executable settings off projects.*, general state and fleet queries.
-- Freeze the operator's ordered list separately from the evidence on a run.
ALTER TABLE project_environments ADD COLUMN named_checks jsonb NOT NULL DEFAULT '[]'
    CHECK (jsonb_array_length(named_checks) <= 4 AND (named_checks='[]' OR verify<>''));
ALTER TABLE runs
    ADD COLUMN named_checks jsonb NOT NULL DEFAULT '[]',
    ADD COLUMN checks jsonb NOT NULL DEFAULT '[]';
ALTER TABLE acceptance_checks ADD COLUMN checks jsonb NOT NULL DEFAULT '[]';

-- All checks must refer to the same candidate, in the order configured.
-- An absent list was the only possible setting before this migration.
CREATE FUNCTION named_checks_passed(wanted jsonb, actual jsonb, tree text)
RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE
        WHEN coalesce(wanted,'[]')='[]' THEN coalesce(actual,'[]')='[]'
        WHEN jsonb_typeof(wanted)='array' AND jsonb_typeof(actual)='array'
        THEN jsonb_array_length(actual)=1+jsonb_array_length(wanted)
         AND NOT EXISTS (
            SELECT FROM jsonb_array_elements(actual) WITH ORDINALITY AS receipts(item,n)
            WHERE (item->>'status'='passed' AND item->>'tree'=tree
                AND jsonb_typeof(item->'checked_ms')='number'
                AND jsonb_typeof(item->'duration_ms')='number'
                AND item->>'label'=CASE WHEN n=1 THEN 'Verification'
                    ELSE wanted->(n::int-2)->>'label' END) IS NOT TRUE)
        ELSE false END
$$;

-- Bind new integrated checks to the saved list. Preserve the previous
-- byte representation when the environment has no additional checks.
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
                || CASE WHEN e.named_checks<>'[]' THEN jsonb_build_object('named_checks',e.named_checks)
                    ELSE '{}'::jsonb END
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

CREATE OR REPLACE FUNCTION acceptance_seal(a acceptance_checks) RETURNS bytea LANGUAGE sql STABLE AS $$
    SELECT sha256(convert_to(jsonb_build_array(a.id,a.run_id,a.login,a.project_id,a.machine_id,
        a.source,a.commit_id,a.number,a.merge,a.passed,CASE WHEN a.checks='[]' THEN to_jsonb(a.log)
            ELSE jsonb_build_array(a.log,a.checks) END,a.drive,extract(epoch FROM a.finished_at))::text,'UTF8'))
$$;

CREATE OR REPLACE VIEW acceptance_current AS
SELECT a.id,a.run_id,a.commit_id,a.login
FROM acceptance_checks a JOIN acceptance_sources s USING(run_id,login,project_id,machine_id)
WHERE a.status='passed' AND a.passed AND NOT a.cancel_requested AND a.finished_at IS NOT NULL
    AND s.approved AND NOT s.paused AND s.paired AND a.source=s.source
    AND a.seal=acceptance_seal(a) AND acceptance_proofs(a)
    AND named_checks_passed(a.source#>'{target,named_checks}',a.checks,a.source->>'tree')
    AND (a.source#>>'{target,live_drive}'='' OR a.drive->'passed'='true')
    AND ((a.number IS NULL AND a.source#>>'{github,ci}'<>'required')
         OR (a.number IS NOT NULL AND a.merge->'ready'='true'))
    AND NOT EXISTS (SELECT FROM acceptance_checks n WHERE n.run_id=a.run_id
        AND (n.created_at,n.id)>(a.created_at,a.id));

-- Refresh the view's snapshot of runs.* so forecasts can match exact settings.
CREATE OR REPLACE VIEW timed_deliveries AS
    SELECT r.* FROM runs r
    WHERE r.kind IN ('build','sprint') AND r.job_parent IS NULL AND r.job_wake='off'
      AND NOT r.cancel_requested AND NOT r.interrupted
      AND r.started_at >= r.created_at AND r.finished_at > r.started_at
      AND r.finished_at <= statement_timestamp()
      AND named_checks_passed(r.named_checks,
            CASE WHEN r.delivery IS NULL THEN r.checks ELSE r.delivery#>'{rounds,-1,checks}' END,
            CASE WHEN r.delivery IS NULL THEN r.checks#>>'{0,tree}' ELSE r.delivery#>>'{rounds,-1,tree}' END)
      AND ((r.status='complete' AND r.kind='build' AND r.verify='' AND r.delivery IS NULL)
        OR (r.status='verified' AND r.verify<>'' AND
           (r.delivery IS NULL OR r.delivery->>'stage'=CASE WHEN r.delivery->>'planner' IS NULL
                THEN 'approved' ELSE 'concluded' END)));

-- Keep old Git proof hashes valid and bind the full ordered scripts on new work.
CREATE OR REPLACE FUNCTION reviewed_version(r runs) RETURNS bytea LANGUAGE sql STABLE AS $$
    SELECT sha256(convert_to(jsonb_build_array(
        r.id,c.id,c.project_id,c.owner_login,r.kind,extract(epoch FROM r.finished_at),
        r.machine_id,r.environment_revision,r.dev,
        CASE WHEN r.revit_year='' AND r.pack_versions=coalesce((SELECT jsonb_object_agg(id,1) FROM unnest(r.packs) id),'{}')
             THEN to_jsonb(r.packs) ELSE jsonb_build_array(r.packs,r.pack_versions,r.revit_year) END,
        CASE WHEN r.named_checks='[]' THEN to_jsonb(r.verify)
            ELSE jsonb_build_array(r.verify,r.named_checks) END,r.verification,r.delivery,
        encode(sha256(convert_to(r.diff,'UTF8')),'hex')
    )::text,'UTF8'))
    FROM conversations c WHERE c.id=r.conversation_id
      AND named_checks_passed(r.named_checks,r.delivery#>'{rounds,-1,checks}',r.delivery#>>'{rounds,-1,tree}')
$$;
