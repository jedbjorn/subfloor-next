-- Recent chat page ($4 NULL) or a bounded board slice by assignment kind.
-- Select before loading patches, evidence or clocks. Job wakes stay attached
-- to their originating turn, including when a follow-up is still running.
WITH selected AS MATERIALIZED (
 SELECT r.id
 FROM runs r JOIN conversations c ON r.conversation_id=c.id
 JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
 LEFT JOIN runs f ON $4::text IS NOT NULL AND f.id=last_follow_up(r.id) AND f.conversation_id=c.id
 WHERE ($5::uuid IS NULL OR (r.created_at,r.id)<(SELECT created_at,id FROM runs WHERE conversation_id=$1 AND id=$5))
   AND ($6::uuid IS NULL OR r.id=$6)
   -- A unit of a sprint is on the sprint's card, not one of its own.
   AND ($4 IS NULL OR r.sprint_run IS NULL)
   AND c.project_id=$2 AND c.owner_login=$3 AND
       (($4 IS NOT NULL AND r.kind=$4 AND r.job_parent IS NULL) OR ($4 IS NULL AND r.conversation_id=$1))
 ORDER BY CASE WHEN $4 IS NULL THEN 0
               WHEN r.job_wake='pending' OR f.job_wake='pending' OR coalesce(f.status,r.status) IN ('running','queued') THEN 0
               WHEN (coalesce(f.status,r.status) IN ('failed','blocked','cancelled') OR coalesce(f.job_wake,r.job_wake)='skipped')
                 AND board_stop(r.id,$2,$3)->>'history'='false' THEN 1
               -- A finished candidate with a pending merge still needs its row.
               WHEN EXISTS(SELECT FROM pull_requests p WHERE p.run_id=r.id AND p.state='open'
                    AND (p.approved_tree IS NOT NULL OR NOT p.draft)) THEN 1
               ELSE 2 END,
          r.created_at DESC,r.id DESC LIMIT 50
), page AS (
 SELECT r.id,r.lane,(r.reserve_held AND r.status='blocked') AS reserve_held,q.request_id,r.mixed_helpers,u.cached_input_tokens,r.skills,r.feature_id,w.work_ref,w.feature_ref,r.workload,r.provider,r.model_override,r.context_stats,r.model,r.effort,r.kind,r.conversation_id,r.created_at,r.finished_at,r.status,r.progress,r.on_hold,r.worktree,
        (r.setup_grant IS NOT NULL AND (r.setup_taken OR coalesce((r.context_stats->>'receipt')::int,0)>0)) AS setup,r.cancel_requested,CASE WHEN r.kind<>'ask' THEN
            run_clock(r) || jsonb_build_object('waits',operator_waits(r.id,r.conversation_id)) END AS timing,
        CASE WHEN $4 IS NULL AND r.delivery IS NOT NULL AND (r.status='verified' OR (r.status='running' AND r.delivery->>'stage'='merging'))
             THEN git_handoff(r,$2) AND r.delivery#>>'{part,local}' IS DISTINCT FROM 'true' ELSE false END AS git_handoff,
        (r.worktree<>'' AND EXISTS (
            SELECT FROM runs later WHERE later.conversation_id=r.conversation_id
              AND (later.created_at,later.id)>(r.created_at,r.id) AND later.worktree=r.worktree
              AND later.kind IN ('build','sprint'))) AS worktree_may_be_newer,
        -- Unfinished reviewed work keeps its launch scope. Say when a spec of
        -- its feature changed since, without ever changing what it works to.
        (r.delivery IS NOT NULL AND r.feature_id IS NOT NULL AND r.status IN ('queued','running','blocked')
            AND EXISTS (SELECT FROM documents d WHERE d.project_id=$2 AND d.feature_id=r.feature_id
                AND d.kind='spec' AND NOT d.frozen AND d.updated_at>r.created_at)) AS spec_changed,
        CASE WHEN r.delivery IS NULL THEN NULL
             WHEN $4 IS NOT NULL THEN ((r.delivery - 'decisions' - 'decision_ids' - 'respecs') #- '{plan,spec}' #- '{plan,reason}' #- '{conclusion,summary}')
                || jsonb_build_object('units',coalesce((
                    SELECT jsonb_agg(item-'task'-'summary'-'before'-'after' ORDER BY n)
                    FROM jsonb_array_elements(r.delivery->'units') WITH ORDINALITY AS units(item,n)
                ),'[]'::jsonb),'rounds',coalesce((
                    SELECT jsonb_agg(((item-'verification'-'findings') #- '{drive,log}')
                        || jsonb_strip_nulls(jsonb_build_object('evidence',left(item->>'evidence',800),
                            'gaps',left(objections(item),800))) ORDER BY n)
                    FROM jsonb_array_elements(r.delivery->'rounds') WITH ORDINALITY AS rounds(item,n)
                ),'[]'::jsonb))
             -- Only new feature snapshots start with the host's URL line.
             -- Leave old snapshots and the entire operator scope untouched.
             ELSE (r.delivery - 'decisions') || jsonb_build_object('scope',
                 CASE WHEN starts_with(r.feature_context,'Project links (feature then specs) ')
                      THEN substr(r.feature_context,strpos(r.feature_context,E'\n')+1)
                      ELSE coalesce(r.feature_context,'') END || coalesce(r.delivery->>'decisions','')) END AS delivery,
        CASE WHEN $4 IS NOT NULL THEN left(r.prompt,800) ELSE r.prompt END AS prompt,
        r.unspoken,r.input_open,r.live_message,r.lead_policy,r.route_reason,r.limited,r.resume,run_ms(r.resume_at) AS resume_ms,r.commands,CASE WHEN $4 IS NOT NULL THEN left(r.answer,800) ELSE r.answer END AS answer,
        CASE WHEN $4 IS NOT NULL THEN '[]'::jsonb ELSE COALESCE((
            SELECT jsonb_agg(jsonb_build_object('id',i.id,'body',i.body,'status',i.status,
                'stage',i.stage,'round',i.round,'unit',i.unit,'provider',CASE
                    WHEN i.unit IS NOT NULL THEN (r.delivery->'units'->(i.unit-1))#>>'{developer,provider}'
                    WHEN i.stage='repair' THEN
                    coalesce((r.delivery->'rounds'->(i.round-1))#>>'{developer,provider}',r.delivery#>>'{repairer,provider}')
                    ELSE r.provider END,
                'created_at',i.created_at,'accepted_at',i.accepted_at)
                ||jsonb_strip_nulls(jsonb_build_object('unspoken',nullif(i.unspoken,false),'files',chat_file_items(r.id,i.id)))
                ORDER BY i.position)
            -- Answers to an agent's questions have their own entry (`answers`).
            FROM run_inputs i WHERE i.run_id=r.id AND NOT EXISTS(SELECT FROM question_answers a WHERE a.id=i.id)),'[]'::jsonb) END AS inputs,
        CASE WHEN $4 IS NOT NULL THEN '[]'::jsonb ELSE coalesce((
            SELECT jsonb_agg(question_info(q) ORDER BY q.created_at)
            FROM run_questions q WHERE q.run_id=r.id),'[]'::jsonb) END AS questions,
        CASE WHEN $4 IS NULL THEN answer_items(r.id) END AS answers,
        CASE WHEN $4 IS NULL THEN asked_items(r.id) END AS asked,
        r.dev,r.verify,r.checks,r.machine_id,r.environment_revision,r.packs,r.pack_versions,r.revit_year,r.job_wake,r.job_parent,
        r.live_drive IS NOT NULL AS live_drive,nullif(r.release_news IS NOT NULL,false) AS release_ended,
        (SELECT jsonb_build_object('id',f.id,'status',f.status,'progress',f.progress,'input_open',f.input_open,
            'live_message',f.live_message,'timing',run_clock(f),'cancel_requested',f.cancel_requested,
            'resume_ms',run_ms(f.resume_at),'job_wake',f.job_wake)
            FROM runs f WHERE f.id=last_follow_up(r.id) AND f.conversation_id=r.conversation_id) AS job_followup,
        COALESCE((SELECT jsonb_agg(jsonb_build_object('id',j.id,'label',j.label,'state',j.state,
            'exit_code',j.exit_code,'cancel_requested',j.cancel_requested,'restarts',j.restarts) ORDER BY j.id)
            FROM (SELECT * FROM background_jobs WHERE source_run=r.id
                ORDER BY (state IN ('running','queued')) DESC,id DESC
                LIMIT CASE WHEN $4 IS NOT NULL THEN 24 END) j),'[]') AS jobs,
        CASE WHEN $4 IS NOT NULL THEN '' ELSE left(r.verification,65536) END AS verification,
        CASE WHEN $4 IS NOT NULL THEN '' ELSE left(r.diff,65536) END AS diff,
        (length(r.diff)>65536) AS diff_truncated
 -- $7: only these chats' rows of the slice. Null for all.
 FROM (SELECT s.id FROM selected s JOIN runs x USING(id) WHERE $7::uuid[] IS NULL OR x.conversation_id=ANY($7)) chosen
 JOIN runs r USING(id)
 LEFT JOIN LATERAL (
     SELECT * FROM work_references WHERE run_id=coalesce(work_of(r.job_parent),r.id) LIMIT 1
 ) w ON w.conversation_id=r.conversation_id AND w.project_id=$2 AND w.owner_login=$3
 LEFT JOIN model_usage u ON u.run_id=r.id AND u.step='lead'
 LEFT JOIN run_requests q ON q.run_id=r.id
)
SELECT CASE WHEN mixed_helpers IS NULL THEN to_jsonb(page)-'mixed_helpers' ELSE to_jsonb(page) END
||jsonb_strip_nulls(jsonb_build_object('spec_review',(
 SELECT jsonb_build_object('document_id',document_id,'revision',revision,'title',title,
                           'number',number,'feature_id',page.feature_id,'feature_ref',feature_ref)
 FROM spec_reviews WHERE $4 IS NULL AND run_id=page.id
),'stream_split',(
 SELECT jsonb_build_object('stream_id',stream_id,'name',snapshot->>'name','number',number,
                           'proposed',page.status='complete' AND children IS NOT NULL)
 FROM stream_splits WHERE $4 IS NULL AND page.kind='ask' AND run_id=page.id
),'question',(
 SELECT question FROM check_in WHERE id=page.id AND owner_login=$3 AND question IS NOT NULL
),'subagents',(
 SELECT nullif(sum(a.running),0) FROM subagent_activity a
 WHERE a.work_id=page.id OR (page.kind='sprint' AND a.work_id IN (
     SELECT id FROM runs WHERE sprint_run=page.id))
),'research',(
 -- Receipts for research this turn started through the lead tool.
 SELECT jsonb_agg(jsonb_build_object('id',x.id,'number',x.seq,'title',
          CASE WHEN char_length(x.line)<=80 THEN x.line ELSE rtrim(left(x.line,79))||'…' END,
          'status',x.status,'failure',x.failure,'searches',x.searches,'fetches',x.fetches,
          'lead',x.lead,'mode',x.mode,'restarts',nullif(x.restarts,0),
          'wait_until',extract(epoch FROM x.wait_until)::bigint,
          'held',CASE WHEN x.status='queued' THEN x.held END) ORDER BY x.seq)
 FROM (SELECT *,btrim(split_part(question,E'\n',1),E' \t\r') AS line FROM research_runs
       WHERE $4 IS NULL AND parent_run_id=page.id AND login=$3) x
),'result_id',(
 SELECT id FROM unseen_results WHERE $4 IS NULL AND run_id=page.id AND kind='work'
   AND conversation_id=$1 AND project_id=$2 AND owner_login=$3
),'records',(
 -- What this turn's agent wrote to the project's records (`records`).
 SELECT jsonb_agg(jsonb_build_object('kind',w.kind,'id',w.item_id,'action',w.action,
          'number',w.number,'title',w.title,'detail',w.detail,'role',w.role)
          ||jsonb_strip_nulls(jsonb_build_object('result_id',u.id)) ORDER BY w.id)
 FROM run_record_writes w LEFT JOIN unseen_results u ON u.receipt=w.id AND u.owner_login=$3
     AND u.project_id=$2 AND u.conversation_id=$1 WHERE $4 IS NULL AND w.run_id=page.id AND w.project_id=$2
),'leftovers',(
 -- What was still in the worktree when its merged work was cleared away.
 SELECT jsonb_agg(jsonb_build_object('id',l.id,'source',l.source,'saved',l.patch IS NOT NULL,'count',l.count,'size',l.size,
          'files',l.files,'at_ms',run_ms(l.saved_at)) ORDER BY l.saved_at)
 FROM worktree_leftovers l WHERE $4 IS NULL AND l.run_id=page.id
),'role_messages',CASE WHEN $4 IS NULL THEN role_message_items(page.id,$3) END
 -- What the role proposed to start in this turn (`launch`).
 ,'launch',CASE WHEN $4 IS NULL THEN launch_proposal_item(page.id) END
 -- A plain plan can be edited before launch. The reply remains the source.
 ,'plan_sprint',CASE WHEN $4 IS NULL AND page.kind='ask' THEN (
    SELECT jsonb_build_object('id',s.id,'conversation_id',s.conversation_id)
    FROM plan_sprints l JOIN runs s ON s.id=l.sprint JOIN conversations c ON c.id=s.conversation_id
    WHERE l.reply=page.id AND c.project_id=$2 AND c.owner_login=$3 AND s.kind='sprint') END
 ,'check_advice',CASE WHEN page.kind='sprint' AND page.status='blocked' AND page.verify=''
     THEN nullif(work_progress(page.kind,page.status,page.progress,$2),page.progress) END
 ,'board',CASE WHEN page.kind<>'ask' AND
     (page.status IN ('failed','blocked','cancelled') OR page.job_followup IS NOT NULL OR page.job_wake='skipped')
     THEN board_stop(coalesce(work_of(page.job_parent),page.id),$2,$3) END
 -- What the person added to it (`files`).
 ,'files',CASE WHEN $4 IS NULL THEN chat_file_items(page.id,NULL) END
 -- The role it offered to take the work to (`handoff`).
 ,'handoff',CASE WHEN $4 IS NULL THEN handoff_offer_item(page.id) END
 -- What approved work meant for its Roadmap card (`delivery::card`).
 ,'card',CASE WHEN page.delivery IS NOT NULL THEN delivery_card_item(page.id) END
 -- Actual sprint handoffs survive transitions and reload. The envelope
 -- and its parallel units each have their own durable step history.
 ,'assignments',CASE WHEN $4 IS NULL AND (page.kind='sprint' OR page.work_ref ? 'unit') THEN (
    SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object(
        'role',s.seat,'lane',s.lane,'step',s.step,'round',s.step_round+1,
        'unit',coalesce(w.unit,i.unit),'status',s.status))
        ORDER BY s.created_at,s.id)
    FROM (SELECT id,sprint_item FROM runs WHERE id=page.id OR sprint_run=page.id) e
    JOIN runs s ON s.parent_run=e.id AND s.seat IS NOT NULL AND s.lane IS NOT NULL
    LEFT JOIN work_items w ON w.id=e.sprint_item
    LEFT JOIN work_items i ON i.id=s.item_id
 ) END
 -- Units that run side by side, each with the run that builds it.
 ,'unit_runs',CASE WHEN page.kind='sprint' AND (page.delivery->>'parallel'='true' OR page.delivery ? 'branch') THEN (
    SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object('unit',w.unit,'order',w.position,'title',w.title,'kind',w.kind,
        'state',w.state,'waits',w.waits,'left_out',nullif(w.skipped,false),'paused',nullif(w.on_hold,false),'started_ms',w.started_ms,'ended_ms',w.ended_ms,'run',u.id,
        'conversation_id',CASE WHEN u.id IS NOT NULL THEN u.conversation_id END,'status',u.status,
        'stage',u.delivery->>'stage','progress',left(u.progress,240),
        'question',CASE WHEN NOT u.question_set_aside THEN u.question END,
        'resume_ms',CASE WHEN u.status='blocked' THEN run_ms(u.resume_at) END,
        'rounds',nullif(jsonb_array_length(u.delivery->'rounds'),0),
        'check',u.delivery#>>'{rounds,-1,check}','verdict',u.delivery#>>'{rounds,-1,verdict}',
        'seat',st.seat,'lane',st.lane,
        'lead',CASE WHEN st.id IS NOT NULL THEN jsonb_build_object('provider',st.provider,'model',st.model,'effort',st.effort)
            ELSE coalesce(u.delivery#>'{rounds,-1,developer}',w.developer) END)) ORDER BY w.position)
    FROM work_items w LEFT JOIN runs u ON u.id=w.unit_run
    LEFT JOIN LATERAL (SELECT s.id,s.seat,s.lane,s.provider,s.model,s.effort FROM runs s
        WHERE s.status='running' AND s.seat IS NOT NULL AND s.parent_run=coalesce(u.id,w.run_id)
          AND (u.id IS NOT NULL OR s.item_id=w.id) LIMIT 1) st ON true
    WHERE w.run_id=page.id) END
))||CASE WHEN $4 IS NULL AND page.delivery IS NOT NULL THEN jsonb_build_object(
 'delivery_documents',(
    SELECT jsonb_build_object(
        'spec',jsonb_build_object('id',s.id,'number',sn.number,'title',s.title,'revision',s.revision),
        -- A mini-sprint has none.
        'doc',CASE WHEN d.doc_id IS NOT NULL THEN jsonb_build_object('id',gn.document_id,'number',gn.number,'title',gn.original_title) END)
    FROM delivery_documents d JOIN documents s ON s.id=d.spec_id AND s.project_id=$2 AND s.frozen
    JOIN document_numbers sn ON sn.document_id=s.id AND sn.project_id=$2
    LEFT JOIN document_numbers gn ON gn.document_id=d.doc_id AND gn.project_id=$2
    WHERE d.run_id=page.id),
 'delivery_flags',ARRAY(
    SELECT jsonb_build_object('id',n.flag_id,'number',n.number,'title',n.original_title)
    FROM delivery_flags f JOIN flag_numbers n ON n.flag_id=f.flag_id AND n.project_id=$2
    WHERE f.run_id=page.id ORDER BY n.number)
) ELSE '{}'::jsonb END||jsonb_build_object('outputs', coalesce((
 SELECT jsonb_agg(output_info(o.id,o.name,o.kind,o.expires_at,o.kept_at,o.drive_round,
        octet_length(o.bytes),page.status NOT IN ('queued','running'))
        || jsonb_strip_nulls(jsonb_build_object('result_id',u.id)) ORDER BY o.name)
 FROM outputs o LEFT JOIN unseen_results u ON $4 IS NULL AND u.kind='file' AND u.run_id=o.run_id
       AND u.source_id=o.id AND u.owner_login=$3 AND u.project_id=$2 AND u.conversation_id=$1
 WHERE o.run_id=page.id AND o.acceptance_id IS NULL AND $4 IS DISTINCT FROM 'build'),'[]'::jsonb))
FROM page ORDER BY CASE WHEN $4 IS NOT NULL THEN page.created_at END DESC, page.created_at ASC,page.id ASC
