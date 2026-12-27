-- An active shared target can install and verify its own runner with
-- Tailscale. No private SSH alias is needed to queue its integration check.
-- Keep the signed evidence unchanged. Dispatch reserves the same guest
-- and revalidates the live tag, peer ID and actual runner before use.
CREATE OR REPLACE VIEW acceptance_sources AS
SELECT r.id AS run_id,c.owner_login AS login,p.id AS project_id,p.path,p.machine_id,
       r.delivery->>'maintenance_base' IS NOT NULL AS maintenance,s.paused,
       d.kind='local' OR d.runner<>'' OR (d.kind='tailscale' AND d.platform IN ('linux','macos')
           AND EXISTS(SELECT FROM box_aliases a JOIN test_boxes t ON t.machine_id=a.box_id
                      WHERE a.machine_id=d.id AND t.live AND t.peer_id IS NOT NULL
                        AND t.platform=d.platform)) AS paired,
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
