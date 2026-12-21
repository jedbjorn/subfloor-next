-- A re-invitation is a fresh grant. Keep older, operator-owned evidence but
-- never accept a stale preview or resume work from the previous grant.
ALTER TABLE members ADD COLUMN grant_id uuid NOT NULL DEFAULT gen_random_uuid();

-- One snapshot for admission, dispatch, final confirmation and later reads.
-- The settings and receipt IDs move even when an edit restores an old value.
CREATE VIEW acceptance_sources AS
SELECT r.id AS run_id,c.owner_login AS login,p.id AS project_id,p.path,p.machine_id,
       r.delivery->>'maintenance_base' IS NOT NULL AS maintenance,s.paused,d.kind='local' OR d.runner<>'' AS paired,
       git_handoff(r,p.id,true) AS approved,
       jsonb_build_object(
           'base',r.delivery#>>'{rounds,-1,base}','tree',r.delivery#>>'{rounds,-1,tree}',
           'approval',encode(r.review_fingerprint,'hex'),'grant',m.grant_id,'role',m.role,
           'path',p.path,'pause_revision',s.pause_revision,
           'target',jsonb_build_object('id',d.id,'kind',d.kind,'platform',d.platform,'name',d.name,
               'revision',p.environment_revision,'machine_revision',d.revision,'settings_revision',e.revision,
               'verify',e.verify,'live_drive',e.live_drive,'packs',e.packs),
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

CREATE TABLE acceptance_checks (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    login text NOT NULL,
    machine_id uuid NOT NULL,
    request_id uuid NOT NULL UNIQUE,
    revision text NOT NULL,
    source jsonb NOT NULL,
    commit_id text NOT NULL,
    number integer CHECK (number>0),
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    finished_at timestamptz,
    status text NOT NULL DEFAULT 'queued' CHECK (status IN
        ('queued','running','cancelled','blocked','passed','failed')),
    cancel_requested boolean NOT NULL DEFAULT false,
    detail text NOT NULL DEFAULT 'Queued for the dev check.',
    merge jsonb,
    passed boolean,
    log text NOT NULL DEFAULT '',
    drive jsonb,
    seal bytea
);
CREATE UNIQUE INDEX acceptance_machine ON acceptance_checks(machine_id) WHERE status IN ('queued','running');
CREATE UNIQUE INDEX acceptance_pending ON acceptance_checks(run_id) WHERE status IN ('queued','running');
CREATE INDEX acceptance_history ON acceptance_checks(run_id,created_at DESC,id DESC);

CREATE TABLE acceptance_decisions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    check_id uuid NOT NULL REFERENCES acceptance_checks ON DELETE CASCADE,
    login text NOT NULL,
    request_id uuid NOT NULL UNIQUE,
    revision text NOT NULL,
    commit_id text NOT NULL,
    decision text NOT NULL CHECK(decision IN ('needed','none','released')),
    confirmed_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX acceptance_decision_history ON acceptance_decisions(check_id,confirmed_at DESC,id DESC);

-- Reuse private media storage, expiry and global byte budget, separately
-- from the review rounds and the report that already belong to this run.
ALTER TABLE outputs ADD COLUMN acceptance_id uuid REFERENCES acceptance_checks ON DELETE CASCADE;
CREATE INDEX acceptance_media ON outputs(acceptance_id) WHERE acceptance_id IS NOT NULL;

CREATE FUNCTION acceptance_seal(a acceptance_checks) RETURNS bytea LANGUAGE sql STABLE AS $$
    SELECT sha256(convert_to(jsonb_build_array(a.id,a.run_id,a.login,a.project_id,a.machine_id,
        a.source,a.commit_id,a.number,a.merge,a.passed,a.log,a.drive,extract(epoch FROM a.finished_at))::text,'UTF8'))
$$;

CREATE FUNCTION acceptance_proofs(a acceptance_checks) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT NOT EXISTS (
        SELECT FROM jsonb_array_elements(a.drive->'proofs') proof WHERE NOT EXISTS (
            SELECT FROM outputs o WHERE o.acceptance_id=a.id AND o.run_id=a.run_id
                AND o.id::text=proof->>'id' AND o.name=proof->>'name' AND o.kind=proof->>'kind'
                AND (o.expires_at<=statement_timestamp() OR encode(sha256(o.bytes),'hex')=proof->>'sha256')
        )
    )
$$;

-- The host also checks local HEAD before authorizing a decision. A
-- notification can describe only that as-of decision on the latest proof.
CREATE VIEW acceptance_current AS
SELECT a.id,a.run_id,a.commit_id,a.login
FROM acceptance_checks a JOIN acceptance_sources s USING(run_id,login,project_id,machine_id)
WHERE a.status='passed' AND a.passed AND NOT a.cancel_requested AND a.finished_at IS NOT NULL
    AND s.approved AND NOT s.paused AND s.paired AND a.source=s.source
    AND a.seal=acceptance_seal(a) AND acceptance_proofs(a)
    AND (a.source#>>'{target,live_drive}'='' OR a.drive->'passed'='true')
    AND ((a.number IS NULL AND a.source#>>'{github,ci}'<>'required')
         OR (a.number IS NOT NULL AND a.merge->'ready'='true'))
    AND NOT EXISTS (SELECT FROM acceptance_checks n WHERE n.run_id=a.run_id
        AND (n.created_at,n.id)>(a.created_at,a.id));

CREATE OR REPLACE VIEW maintenance_deployment_signals AS
SELECT a.run_id,d.id AS decision_id,d.confirmed_at
FROM acceptance_current a JOIN acceptance_decisions d
    ON d.check_id=a.id AND d.login=a.login AND d.commit_id=a.commit_id
WHERE d.decision='needed' AND NOT EXISTS (
    SELECT FROM acceptance_decisions n WHERE n.check_id=d.check_id
        AND (n.confirmed_at,n.id)>(d.confirmed_at,d.id));

CREATE OR REPLACE VIEW machine_work AS
    SELECT r.machine_id,c.project_id,r.status
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status IN ('queued','running') AND r.kind IN ('build','sprint')
    UNION ALL SELECT machine_id,project_id,'follow_up' FROM eligible_job_follow_ups
    UNION ALL SELECT machine_id,project_id,status FROM acceptance_checks WHERE status IN ('queued','running');

CREATE OR REPLACE VIEW harness_work AS
    SELECT EXISTS(SELECT FROM runs WHERE status IN ('queued','running') OR job_wake='pending' OR input_open)
        OR EXISTS(SELECT FROM background_jobs WHERE state IN ('queued','running'))
        OR EXISTS(SELECT FROM acceptance_checks WHERE status IN ('queued','running')) AS busy,
        (SELECT paused FROM machine_maintenance WHERE machine_id='00000000-0000-0000-0000-000000000001') AS paused;
