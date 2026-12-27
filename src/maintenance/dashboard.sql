SELECT jsonb_build_object('roster_revision',maintenance_roster($6)->>'revision',
    'revision',coalesce(l.revision,0),'lead',l.lead,'owner',$6::text='local','projects',coalesce((
    SELECT jsonb_agg(jsonb_build_object(
        'id',p.id,'name',p.name,'repository',coalesce(g.repository,''),
        'github_revision',coalesce(g.revision,0),'environment_revision',p.environment_revision,
        'revision',coalesce(s.revision,0),'mode',coalesce(s.mode,'off'),
        'run_by',CASE WHEN s.mode<>'off' AND s.login<>m.login THEN CASE s.login WHEN 'local' THEN $7::text ELSE s.login END END,
        'events',jsonb_build_object(
            'revision',event_revision(s,$3),'action',coalesce(s.event_action,'off'),
            'availability',CASE WHEN s.event_pin<>$3 THEN 'changed' ELSE $4::text END,
            'repository_id',s.event_repository::text,'installation_id',$5::text,
            'today',(SELECT count(*) FROM maintenance_events v WHERE v.project_id=p.id
                AND v.started_on=(now() AT TIME ZONE 'UTC')::date),
            'last',(SELECT jsonb_build_object('source',v.source,'number',v.number,
                'package',n.package,'ecosystem',n.ecosystem,'work_ref',w.work_ref,
                'at_ms',run_ms(v.received_at),'status',v.status,'reason',v.reason,'run_id',v.run_id)
                FROM maintenance_events v LEFT JOIN maintenance_event_labels n ON n.event_id=v.id
                LEFT JOIN work_references w ON w.run_id=v.run_id AND w.project_id=p.id AND w.owner_login=m.login
                WHERE v.revision=s.event_revision AND v.project_id=p.id
                ORDER BY v.received_at DESC LIMIT 1)),
        'notify',jsonb_build_object(
            'revision',notify_revision(s,$1),'enabled',s.notify_pin IS NOT NULL,
            'availability',CASE WHEN s.notify_pin<>$1 THEN 'changed' ELSE $2::text END,
            'last',(SELECT jsonb_build_object('kind',n.kind,'at_ms',run_ms(n.attempted_at),
                'status',CASE WHEN n.accepted THEN 'accepted' ELSE 'unconfirmed' END)
                FROM maintenance_notifications n WHERE n.revision=s.notify_revision
                ORDER BY n.attempted_at DESC LIMIT 1)),
        'dev',p.dev,'verify',p.verify,'live_drive',p.live_drive,'paused',mm.paused,
        'pr_local',d.kind='local','ci',coalesce(g.ci,'off'),
        'check_labels',jsonb_path_query_array(e.named_checks,'$[*].label'),
        'checked_ms',run_ms(s.checked_at),
        'alerts',CASE WHEN s.alerts THEN 'complete' WHEN NOT s.alerts THEN 'incomplete' ELSE 'never' END,
        'prs',CASE WHEN s.prs THEN 'complete' WHEN NOT s.prs THEN 'incomplete' ELSE 'never' END,
        'items',coalesce((
            SELECT jsonb_agg((i.facts-'pull_id'-'repository_id') || jsonb_build_object(
                'id',i.id,'source',i.source,'state',i.state,'checked_ms',run_ms(i.checked_at),
                'run_id',CASE WHEN c.id IS NOT NULL THEN i.run_id END,'conversation_id',c.id,'work_ref',w.work_ref,
                'hold',i.hold,'bot_pr',i.bot_pr || (SELECT CASE WHEN r.delivery#>'{bot_pr,ecosystem}' IS NULL THEN '{}'
                    ELSE jsonb_build_object('ecosystem',r.delivery#>'{bot_pr,ecosystem}') END FROM runs r WHERE r.id=i.run_id),
                'covered_by',CASE WHEN i.source='alert' THEN (SELECT coalesce(jsonb_agg(o.number ORDER BY o.number),'[]')
                    FROM maintenance_items o JOIN maintenance_items x ON x.id=i.id
                    WHERE o.project_id=p.id AND o.repository=x.repository AND o.source='pr' AND o.open
                      AND (x.covered_by IS NULL OR o.number=ANY(x.covered_by))) END,
                'can_prepare',coalesce(available AND s.alerts AND s.prs AND i.source='alert'
                    AND i.state IN ('open','blocked') AND i.facts->>'version' IS NOT NULL,false),
                'can_verify',available AND d.kind='local' AND i.source='pr' AND i.state IN ('open','blocked')
            ) ORDER BY i.open DESC,i.checked_at DESC,i.source,i.number)
            FROM (
                SELECT v.*,row_number() OVER (PARTITION BY v.open ORDER BY v.checked_at DESC,v.number) AS pos
                FROM maintenance_status v WHERE v.project_id=p.id AND v.repository=lower(g.repository)
                    AND s.mode<>'off' AND s.checked_at IS NOT NULL
            ) i LEFT JOIN work_references w ON w.run_id=i.run_id AND w.project_id=p.id AND w.owner_login=m.login
                AND w.conversation_id=i.conversation_id
            LEFT JOIN conversations c ON c.id=i.conversation_id AND c.owner_login=m.login
            WHERE i.open OR i.pos<=5
        ),'[]')
    ) ORDER BY lower(p.name),p.id)
    FROM projects p JOIN members m ON m.project_id=p.id AND m.login=$6 AND m.role='admin'
    JOIN project_environments e ON e.project_id=p.id AND e.machine_id=p.machine_id
    JOIN dev_machines d ON d.id=p.machine_id
    JOIN machine_maintenance mm ON mm.machine_id=p.machine_id
    LEFT JOIN github_projects g ON g.project_id=p.id
    LEFT JOIN maintenance_projects s ON s.project_id=p.id
    CROSS JOIN LATERAL (SELECT s.mode IN ('prepare','drive') AND s.login=m.login AND NOT mm.paused
        AND btrim(p.verify)<>'' AND (s.mode<>'drive' OR btrim(p.live_drive)<>'')
        AND NOT EXISTS(SELECT FROM maintenance_attempts a JOIN runs r ON r.id=a.run_id
            WHERE a.project_id=p.id AND r.status IN ('queued','running')) AS available) availability
),'[]')) FROM (SELECT) me LEFT JOIN maintenance_lead l ON l.login=$6
