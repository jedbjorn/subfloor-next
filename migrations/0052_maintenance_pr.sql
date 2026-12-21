-- An unsupported or unconfirmed PR stays visible without a paid assignment.
ALTER TABLE maintenance_items ADD COLUMN hold text CHECK (hold IS NULL OR source='pr');
-- Remember which comparison lost its source without rewriting the saved
-- review or any integrated check. A fresh comparison has a new receipt ID.
ALTER TABLE maintenance_attempts ADD COLUMN stale_receipt text;

-- A local approval and an observation of the original PR are independent.
-- Keep earlier observations visible, even when the candidate, source or
-- GitHub settings no longer match. A fresh comparison can restore readiness.
CREATE VIEW maintenance_pr_reviews AS
SELECT r.id AS run_id,
    jsonb_build_object('number',b->'number','package',b->'package','from',b->'from','to',b->'to',
        'base',b->'base','head',b->'head','tree',b->'tree',
        'local',coalesce(r.delivery#>>'{rounds,-1,tree}'<>b->>'tree',false),
        'receipt',CASE WHEN h.receipt IS NULL OR h.receipt->'number'<>b->'number'
                 OR r.delivery#>'{rounds,-1,tree}'<>b->'tree' THEN r.delivery->'bot_receipt'
            WHEN current_source THEN h.receipt
            ELSE h.receipt || '{"ready":false,"stale":true}' END) AS bot_pr,
    current_source AND h.receipt @> '{"ready":true,"stale":false,"result":"match"}'
        AND h.receipt->'number'=b->'number' AND h.receipt->'base'=b->'base'
        AND h.receipt->'head'=b->'head' AND h.receipt->'tree'=b->'tree' AS ready
FROM maintenance_attempts a JOIN maintenance_items i ON i.id=a.item_id AND i.source='pr'
JOIN runs r ON r.id=a.run_id
LEFT JOIN github_projects g ON g.project_id=a.project_id
LEFT JOIN github_receipts h ON h.run_id=r.id AND h.project_id=a.project_id
    AND h.login='local' AND h.fingerprint=r.review_fingerprint
CROSS JOIN LATERAL (SELECT r.delivery->'bot_pr' AS b) source
CROSS JOIN LATERAL (SELECT i.open AND i.facts=a.facts AND i.hold IS NULL
    AND a.stale_receipt IS DISTINCT FROM h.receipt->>'id'
    AND b->'id'=i.facts->'pull_id' AND b->'repository_id'=i.facts->'repository_id'
    AND b->'number'=i.facts->'number' AND b->'base'=i.facts->'base' AND b->'head'=i.facts->'head'
    AND b->>'repository'=g.repository AND h.revision=g.revision
    AND r.delivery#>'{rounds,-1,base}'=b->'base'
    AND r.delivery#>'{rounds,-1,tree}'=b->'tree' AS current_source) pins;

-- A PR belongs to its own attempt history. It cannot resolve a security
-- alert just because they mention the same dependency.
CREATE OR REPLACE VIEW maintenance_status AS
    SELECT i.id,i.project_id,i.repository,i.source,i.number,i.facts,i.checked_at,i.open,
       a.run_id,a.conversation_id,
       CASE
         WHEN NOT i.open THEN 'closed'
         WHEN i.hold IS NOT NULL THEN 'blocked'
         WHEN a.run_id IS NULL THEN 'open'
         WHEN a.item_id<>i.id THEN 'tracked'
         WHEN a.status IN ('queued','running') THEN a.status
         WHEN a.approved AND a.facts=i.facts AND (i.source='alert' OR pr.ready) THEN 'integration'
         ELSE 'blocked'
       END AS state,i.hold,pr.bot_pr
    FROM maintenance_items i
    LEFT JOIN LATERAL (
        SELECT h.item_id,h.facts,h.run_id,r.conversation_id,r.status,
            CASE WHEN r.status='verified' THEN git_handoff(r,i.project_id,true) END AS approved
        FROM maintenance_attempts h JOIN maintenance_items t ON t.id=h.item_id
        JOIN runs r ON r.id=h.run_id JOIN conversations c ON c.id=r.conversation_id
        WHERE h.project_id=i.project_id AND c.project_id=i.project_id AND c.owner_login='local'
          AND t.repository=i.repository AND t.source=i.source
          AND (i.id=h.item_id OR (i.source='alert' AND maintenance_target(h.facts)=maintenance_target(i.facts)))
        ORDER BY r.created_at DESC,r.id DESC LIMIT 1
    ) a ON true LEFT JOIN maintenance_pr_reviews pr ON pr.run_id=a.run_id;

-- Preserve approval inputs on other work. Pin the original PR even when
-- the newest check is unavailable or its GitHub receipt was disconnected.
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
               'number',CASE WHEN exact_pr THEN b->'number' ELSE h.receipt->'number' END,
               'head',CASE WHEN exact_pr THEN b->'head' ELSE h.receipt->'head' END),
           'receipt',encode(sha256(convert_to(h.receipt::text,'UTF8')),'hex')
       ) || CASE WHEN b IS NOT NULL THEN jsonb_build_object('bot_pr',b)
           ELSE '{}'::jsonb END AS source
FROM runs r JOIN conversations c ON r.conversation_id=c.id
JOIN projects p ON p.id=c.project_id
JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
JOIN project_environments e ON e.project_id=p.id AND e.machine_id=p.machine_id
JOIN dev_machines d ON d.id=p.machine_id
JOIN machine_maintenance s ON s.machine_id=d.id
LEFT JOIN github_projects g ON g.project_id=p.id
LEFT JOIN github_receipts h ON h.run_id=r.id AND h.project_id=p.id AND h.login=m.login
    AND h.fingerprint=r.review_fingerprint
CROSS JOIN LATERAL (SELECT nullif(r.delivery->'bot_pr','null'::jsonb) AS b) bot
CROSS JOIN LATERAL (SELECT r.delivery#>'{rounds,-1,tree}'=b->'tree' AS exact_pr) candidate
WHERE r.kind IN ('build','sprint') AND (r.kind='build' OR r.delivery->>'stage'='concluded')
    AND (p.dev,p.verify,p.live_drive)=(d.name,e.verify,e.live_drive);

-- Preserve every existing subscription and its original scope. The new
-- actions need a fresh explicit opt-in under the usual revision fence.
ALTER TABLE maintenance_projects DROP CONSTRAINT maintenance_projects_event_action_check,
    ADD CHECK (event_action IN ('off','sync','prepare','verify_pr','prepare_and_verify'));

CREATE OR REPLACE VIEW current_maintenance AS
    SELECT a.run_id,i.project_id,i.repository,a.github_revision,a.facts,a.pulls,
        CASE WHEN e.id IS NOT NULL THEN p.event_pin END AS event_pin,
        e.revision AS event_revision,e.repository_id AS event_repository,
        to_char(e.updated_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS"Z"') AS event_updated
    FROM maintenance_attempts a
    JOIN maintenance_items i ON i.id=a.item_id AND i.project_id=a.project_id
    JOIN maintenance_projects p ON p.project_id=i.project_id AND p.policy=a.policy
    JOIN members m ON m.project_id=p.project_id AND m.login=p.login AND m.role='admin'
    JOIN github_projects g ON g.project_id=i.project_id AND lower(g.repository)=i.repository
    JOIN maintenance_lead l ON l.revision=a.model_revision
    LEFT JOIN maintenance_events e ON e.run_id=a.run_id
    WHERE p.mode IN ('prepare','drive') AND a.github_revision=g.revision AND i.open AND i.facts=a.facts
        AND (e.id IS NULL OR (p.event_revision=e.revision AND (
            (e.source='alert' AND p.event_action IN ('prepare','prepare_and_verify'))
            OR (e.source='pr' AND p.event_action IN ('verify_pr','prepare_and_verify')))
            AND e.project_id=i.project_id AND e.number=i.number AND e.source=i.source
            AND e.repository_id=p.event_repository));
