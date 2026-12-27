-- Local settings only. Omit commands, item details, the owner's private
-- notification setup and other admins' accounts. Fence the preview against
-- a replaced membership, repository, environment, lead or authorization.
WITH scope AS (
    SELECT p.id,p.name,p.dev,coalesce(g.repository,'') AS repository,
        btrim(p.verify)<>'' AS checked,btrim(p.live_drive)<>'' AS drive,
        mm.paused,coalesce(s.mode,'off') AS mode,
        s.project_id IS NOT NULL AND NOT s.follow_default AS pinned,
        coalesce((s.follow_default OR s.mode<>'off') AND s.login<>$1,false) AS managed,
        s.project_id IS NULL AS fresh,
        $1='local' AND coalesce(s.event_action<>'off',false) AS events,
        $1='local' AND s.notify_pin IS NOT NULL AS alerts,
        jsonb_build_array(m.grant_id,p.environment_revision,g.revision,s.revision,
            s.policy,s.event_revision,s.notify_revision) AS guard
    FROM projects p JOIN members m ON m.project_id=p.id AND m.login=$1 AND m.role='admin'
    JOIN machine_maintenance mm ON mm.machine_id=p.machine_id
    LEFT JOIN github_projects g ON g.project_id=p.id
    LEFT JOIN maintenance_projects s ON s.project_id=p.id
), summary AS (
    SELECT coalesce(jsonb_agg(to_jsonb(s)-'guard' ORDER BY lower(name),id),'[]') AS projects,
           jsonb_agg(to_jsonb(s) ORDER BY id) AS receipt FROM scope s
)
SELECT jsonb_build_object('projects',projects,'mode',l.default_mode,'lead',l.lead,
    'revision',encode(sha256(convert_to(jsonb_build_array($1,coalesce(l.revision,0),
        coalesce(l.default_revision,0),receipt)::text,'UTF8')),'hex'))
FROM summary LEFT JOIN maintenance_lead l ON l.login=$1
