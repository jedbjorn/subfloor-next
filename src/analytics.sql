-- Global settings → Token analytics (src/analytics.rs), after the v1 Manager's
-- queries. $1 time zone, $2 days, $3 project ('', an ID, 'devops' or 'none'),
-- $4 harness, $5 model, $6 the owner.
WITH since AS (
    SELECT (date_trunc('day', now() AT TIME ZONE $1) - make_interval(days => $2 - 1)) AT TIME ZONE $1 AS at
),
-- Count chat turns, not usage rows or conducted steps. Show compactions
-- by cause without scoring them as lost sessions or inflating the share.
endings AS (
    SELECT (r.started_at AT TIME ZONE $1)::date AS day,r.provider AS harness,
        CASE WHEN r.session_reason='compaction' AND k.cause IS NOT NULL THEN 'compaction_'||k.cause
             ELSE r.session_reason END AS reason, r.session_reason='compaction' AS compacted, count(*) AS turns
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    LEFT JOIN chat_compactions k ON k.id=r.session_compaction
    CROSS JOIN since
    WHERE r.started_at>=since.at AND r.session_parts IS NOT NULL AND r.session_reason NOT IN
        ('new','model_switch','limit_continue','limit_fallback','unavailable')
        AND ($3='' OR c.project_id::text=$3) AND ($4='' OR r.provider=$4)
        AND ($5='' OR coalesce((SELECT u.model FROM model_usage u WHERE u.run_id=r.id AND u.step='lead'
            ORDER BY u.recorded_at LIMIT 1),r.model)=$5)
    GROUP BY 1,2,3,4
),
continuity AS (
    SELECT day,harness,coalesce(sum(turns) FILTER (WHERE NOT compacted),0) AS follow_ups,
        coalesce(sum(turns) FILTER (WHERE reason='continued'),0) AS continued,
        coalesce(json_object_agg(reason,turns) FILTER (WHERE reason<>'continued'),'{}') AS reasons
    FROM endings GROUP BY day,harness
),
-- The filter menus cover all history. Keep just their keys and the timestamp
-- needed for "More". A reviewed receipt from this window may start earlier;
-- the step's exact time is checked in usage below.
choice_usage AS (
    SELECT c.project_id, c.role AS chat_role, coalesce(u.route->>'provider', r.provider) AS harness,
        u.model, CASE WHEN r.delivery IS NULL THEN coalesce(r.started_at,u.recorded_at) ELSE u.recorded_at END AS at
    FROM model_usage u JOIN runs r ON r.id=u.run_id JOIN conversations c ON c.id=r.conversation_id
    UNION ALL
    SELECT c.project_id, c.role, k.provider, coalesce(u.model,k.model), coalesce(k.started_at,k.finished_at,k.created_at)
    FROM chat_compactions k JOIN conversations c ON c.id=k.conversation_id
    LEFT JOIN model_usage u ON u.run_id=k.run_id AND u.step='lead'
    WHERE num_nonnulls(k.input_tokens,k.output_tokens)>0
    UNION ALL
    SELECT c.project_id, c.role, r.provider, u.model, coalesce(k.started_at,k.finished_at,k.created_at)
    FROM chat_closings k JOIN conversations c ON c.id=k.conversation_id
    LEFT JOIN runs r ON r.id=k.run_id LEFT JOIN model_usage u ON u.run_id=r.id AND u.step='lead'
    WHERE num_nonnulls(k.input_tokens,k.output_tokens)>0
    UNION ALL
    SELECT coalesce(c.project_id,x.project_id), c.role, x.lead->>'provider',
        coalesce(x.lead->>'resolved',x.lead->>'model'), coalesce(x.started_at,x.finished_at,x.created_at)
    FROM research_runs x LEFT JOIN conversations c ON c.id=x.conversation_id
    WHERE num_nonnulls(x.input_tokens,x.output_tokens)>0
    UNION ALL
    SELECT c.project_id, c.role, call->>'provider', coalesce(call->>'resolved',call->>'model'),
        coalesce(CASE WHEN r.delivery IS NULL THEN r.started_at END,r.finished_at,r.created_at)
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    CROSS JOIN LATERAL jsonb_array_elements(r.mixed_helpers->'calls') AS calls(call)
    WHERE r.mixed_helpers IS NOT NULL AND num_nonnulls(call->>'input_tokens',call->>'output_tokens')>0
),
choices AS MATERIALIZED (
    SELECT coalesce(c.project_id::text, CASE WHEN c.chat_role='OPS' THEN 'devops' ELSE 'none' END) AS project,
        c.harness,c.model,bool_or(c.at<since.at) AS older
    FROM choice_usage c, since GROUP BY 1,2,3
),
of_project AS (
    SELECT * FROM choices WHERE $3='' OR project=$3
),
-- Cut lead receipts before looking up reviewed steps. A step starts no later
-- than its receipt, so an older reviewed receipt cannot enter this window.
receipts AS MATERIALIZED (
    SELECT u.*, r.conversation_id, r.delivery IS NOT NULL AS conducted, r.provider,
        r.mini_return, r.temporary_mini, r.lane, r.started_at, r.finished_at, r.session_id
    FROM model_usage u JOIN runs r ON r.id=u.run_id CROSS JOIN since
    WHERE CASE WHEN r.delivery IS NULL THEN coalesce(r.started_at,u.recorded_at)
        ELSE u.recorded_at END >= since.at
      AND ($4='' OR coalesce(u.route->>'provider',r.provider)=$4)
      AND ($5='' OR u.model=$5)
),
-- Every recorded token count. A turn's work runs from `started` to `ended`:
-- for a step of reviewed work, the step's own time, not the whole sprint's.
counts AS (
    SELECT c.id AS chat, c.project_id, seat.role,
        CASE WHEN u.mini_return IS NOT NULL OR (u.temporary_mini AND seat.role <> 'PLN') THEN 0
          ELSE coalesce(s.lane, CASE WHEN NOT u.conducted THEN u.lane END,
            CASE WHEN seat.role = c.role THEN c.lane END) END AS lane,
        c.role AS chat_role, c.title, c.owner_login,
        coalesce(u.route->>'provider', u.provider) AS harness, u.model,
        CASE WHEN NOT u.conducted THEN u.started_at ELSE s.started_at END AS started,
        CASE WHEN NOT u.conducted THEN coalesce(u.finished_at, u.recorded_at)
             ELSE coalesce(s.finished_at, u.recorded_at) END AS ended,
        u.recorded_at AS recorded,
        u.input_tokens AS input, u.cached_input_tokens AS cached, u.cache_write_input_tokens AS written,
        u.output_tokens AS output, u.reasoning_output_tokens AS reasoning,
        coalesce(s.session_id, u.session_id) AS session
    FROM receipts u
    JOIN conversations c ON c.id = u.conversation_id
    CROSS JOIN LATERAL (SELECT CASE WHEN u.step IN ('review','recheck','recheck2','liberties') OR u.route->>'seat'='REV' THEN 'REV'
        WHEN u.step IN ('plan','conclusion') THEN 'PLN' ELSE c.role END AS role) seat
    LEFT JOIN LATERAL (
        SELECT s.started_at, s.finished_at, s.lane, s.session_id FROM runs s
        WHERE u.conducted AND s.parent_run = u.run_id AND s.seat = seat.role
          AND s.started_at <= u.recorded_at
          AND (u.step NOT LIKE 'unit%' OR s.item_id =
              (SELECT w.id FROM work_items w WHERE w.run_id = u.run_id AND 'unit' || w.unit = u.step))
        ORDER BY s.started_at DESC LIMIT 1
    ) s ON true
  UNION ALL
    -- A compaction records the model as asked, such as an alias: the turn it
    -- follows has the model that answered, and the seat the chat had then.
    SELECT c.id, c.project_id, c.role, coalesce(r.lane, c.lane), c.role, c.title, c.owner_login,
        k.provider, coalesce(u.model, k.model), k.started_at, k.finished_at, coalesce(k.finished_at, k.created_at),
        k.input_tokens, k.cached_input_tokens, k.cache_write_input_tokens, k.output_tokens, NULL, NULL
    FROM chat_compactions k
    JOIN conversations c ON c.id = k.conversation_id
    LEFT JOIN runs r ON r.id = k.run_id
    LEFT JOIN model_usage u ON u.run_id = r.id AND u.step = 'lead'
    WHERE coalesce(k.started_at,k.finished_at,k.created_at) >= (SELECT at FROM since)
      AND num_nonnulls(k.input_tokens, k.output_tokens) > 0
  UNION ALL
    -- The note a chat writes when it closes, on its last turn's model.
    SELECT c.id, c.project_id, c.role, coalesce(r.lane, c.lane), c.role, c.title, c.owner_login,
        r.provider, u.model, k.started_at, k.finished_at, coalesce(k.finished_at, k.created_at),
        k.input_tokens, k.cached_input_tokens, k.cache_write_input_tokens, k.output_tokens, NULL, NULL
    FROM chat_closings k
    JOIN conversations c ON c.id = k.conversation_id
    LEFT JOIN runs r ON r.id = k.run_id
    LEFT JOIN model_usage u ON u.run_id = r.id AND u.step = 'lead'
    WHERE coalesce(k.started_at,k.finished_at,k.created_at) >= (SELECT at FROM since)
      AND num_nonnulls(k.input_tokens, k.output_tokens) > 0
  UNION ALL
    -- Research started without a chat belongs to no role.
    SELECT coalesce(c.id, x.id), coalesce(c.project_id, x.project_id), c.role, coalesce(r.lane, c.lane),
        c.role, c.title, x.login, x.lead->>'provider', coalesce(x.lead->>'resolved', x.lead->>'model'),
        x.started_at, x.finished_at,
        coalesce(x.finished_at, x.created_at),
        x.input_tokens, NULL, NULL, x.output_tokens, NULL, NULL
    FROM research_runs x
    LEFT JOIN conversations c ON c.id = x.conversation_id
    LEFT JOIN runs r ON r.id = x.parent_run_id
    WHERE coalesce(x.started_at,x.finished_at,x.created_at) >= (SELECT at FROM since)
      AND num_nonnulls(x.input_tokens, x.output_tokens) > 0
  UNION ALL
    -- A subagent's assignment, inside the turn that asked.
    SELECT c.id, c.project_id, c.role, coalesce(r.lane, c.lane), c.role, c.title, c.owner_login,
        call->>'provider', coalesce(call->>'resolved', call->>'model'),
        CASE WHEN r.delivery IS NULL THEN r.started_at END,
        CASE WHEN r.delivery IS NULL THEN r.finished_at END,
        coalesce(r.finished_at, r.created_at),
        (call->>'input_tokens')::bigint, NULL, NULL, (call->>'output_tokens')::bigint, NULL, NULL
    FROM runs r
    JOIN conversations c ON c.id = r.conversation_id
    CROSS JOIN LATERAL jsonb_array_elements(r.mixed_helpers->'calls') AS calls(call)
    WHERE r.mixed_helpers IS NOT NULL
      AND coalesce(CASE WHEN r.delivery IS NULL THEN r.started_at END,r.finished_at,r.created_at)
          >= (SELECT at FROM since)
      AND num_nonnulls(call->>'input_tokens', call->>'output_tokens') > 0
),
usage AS MATERIALIZED (
    SELECT u.chat,
        coalesce(u.project_id::text, CASE WHEN u.chat_role = 'OPS' THEN 'devops' ELSE 'none' END) AS project,
        coalesce(p.name, CASE WHEN u.chat_role = 'OPS' THEN 'DevOps' ELSE 'No project' END) AS project_name,
        u.role,
        -- A seat, named as the app names it: DEV, or DEV 2 where there are more.
        CASE WHEN u.lane = 0 THEN u.role || ' subagent'
             WHEN u.role = 'OPS' THEN 'DevOps'
             WHEN u.role IN ('PLN','DEV','REV')
                  AND (coalesce(u.lane, 1) > 1 OR team_size(p.mode, u.role) > 1)
             THEN u.role || ' ' || coalesce(u.lane, 1)
             ELSE u.role END AS shell,
        CASE WHEN u.owner_login = $6 THEN u.title END AS title,
        u.harness, u.model,
        coalesce(u.started, u.recorded) AS at, u.started, u.ended,
        CASE WHEN u.owner_login = $6 THEN u.session END AS session,
        -- Codex counts cache reads and writes inside its input.
        CASE WHEN u.harness = 'codex' AND u.input IS NOT NULL
             THEN greatest(u.input - coalesce(u.cached, 0) - coalesce(u.written, 0), 0)
             ELSE u.input END AS input,
        u.output, u.cached, u.written, u.reasoning,
        num_nonnulls(u.input, u.cached, u.written, u.output) = 0 AS blank
    FROM counts u
    LEFT JOIN projects p ON p.id = u.project_id
    WHERE ($3='' OR coalesce(u.project_id::text, CASE WHEN u.chat_role='OPS' THEN 'devops' ELSE 'none' END)=$3)
      AND ($4='' OR u.harness=$4) AND ($5='' OR u.model=$5)
),
recent AS MATERIALIZED (
    SELECT u.*, (u.at AT TIME ZONE $1)::date AS day FROM usage u, since WHERE u.at >= since.at
),
-- A session: what one seat of one chat did with one harness on one day.
cards AS (
    SELECT day, chat, project, project_name, role, shell, harness, max(title) AS title,
        min(at) AS started, max(greatest(coalesce(ended, at), at)) AS ended,
        string_agg(DISTINCT model, ', ') AS models,
        sum(input)::bigint AS input, sum(output)::bigint AS output, sum(cached)::bigint AS cached,
        sum(written)::bigint AS written, sum(reasoning)::bigint AS reasoning,
        CASE WHEN bool_and(blank) THEN 'no_usage' WHEN bool_or(blank) THEN 'partial' ELSE 'ok' END AS status,
        (array_agg(session ORDER BY at DESC) FILTER (WHERE session IS NOT NULL))[1] AS session,
        json_agg(DISTINCT ARRAY[(extract(epoch FROM started) * 1000)::bigint,
                                (extract(epoch FROM ended) * 1000)::bigint])
            FILTER (WHERE ended > started) AS spans
    FROM recent
    GROUP BY day, chat, project, project_name, role, shell, harness
),
-- The model most sessions of each role used.
favorites AS (
    SELECT DISTINCT ON (role) role, model, count(*) AS sessions
    FROM (SELECT DISTINCT role, model, day, chat, shell, harness FROM recent
          WHERE role IS NOT NULL AND model IS NOT NULL) used
    GROUP BY role, model
    ORDER BY role, count(*) DESC, model
),
shipped AS (
    SELECT f.id, f.project_id, f.title, f.updated_at, p.name AS project_name, n.number
    FROM features f
    JOIN projects p ON p.id = f.project_id
    LEFT JOIN feature_numbers n ON n.feature_id = f.id
    WHERE f.status = 'shipped' AND ($3 = '' OR f.project_id::text = $3)
),
frozen AS (
    SELECT coalesce(nullif(d.title, ''), f.title) AS title, d.updated_at, p.name AS project_name, n.number
    FROM documents d
    JOIN projects p ON p.id = d.project_id
    LEFT JOIN features f ON f.id = d.feature_id
    LEFT JOIN document_numbers n ON n.document_id = d.id
    WHERE d.kind = 'spec' AND d.frozen AND NOT d.retired AND ($3 = '' OR d.project_id::text = $3)
),
-- The three panels: how many, and the newest five.
panels AS (
    SELECT 'features' AS panel, number, project_name, title,
        row_number() OVER (ORDER BY updated_at DESC, id) AS n, count(*) OVER () AS total
    FROM shipped, since WHERE updated_at >= since.at
  UNION ALL
    SELECT 'specs', number, project_name, title,
        row_number() OVER (ORDER BY updated_at DESC, number), count(*) OVER ()
    FROM frozen, since WHERE updated_at >= since.at
  UNION ALL
    SELECT 'docs', number, project_name, title,
        row_number() OVER (ORDER BY updated_at DESC, id), count(*) OVER ()
    FROM shipped s WHERE NOT EXISTS (SELECT FROM documents d
        WHERE d.feature_id = s.id AND d.project_id = s.project_id AND d.kind = 'doc' AND NOT d.retired)
)
SELECT json_build_object(
    'continuity', (SELECT coalesce(json_agg(json_build_object(
        'day',day,'harness',harness,'follow_ups',follow_ups,'continued',continued,
        'share',continued/nullif(follow_ups,0),'reasons',reasons) ORDER BY day DESC,harness),'[]') FROM continuity),
    'project_count', (SELECT count(*) FROM projects),
    'projects', (SELECT coalesce(json_agg(json_build_object('id', id, 'name', name) ORDER BY lower(name), id), '[]')
        FROM (SELECT id::text, name FROM projects
              UNION SELECT DISTINCT project, CASE project WHEN 'devops' THEN 'DevOps' ELSE 'No project' END
              FROM choices WHERE project IN ('devops', 'none')) every),
    'harnesses', (SELECT coalesce(json_agg(harness ORDER BY harness), '[]')
        FROM (SELECT DISTINCT harness FROM of_project WHERE harness IS NOT NULL) h),
    'models', (SELECT coalesce(json_agg(model ORDER BY model), '[]')
        FROM (SELECT DISTINCT model FROM of_project WHERE model IS NOT NULL) m),
    'older', (EXISTS (SELECT FROM of_project WHERE older AND ($4='' OR harness=$4) AND ($5='' OR model=$5))
           OR EXISTS (SELECT FROM usage, since WHERE usage.at < since.at)),
    'sessions', (SELECT coalesce(json_agg(json_build_object(
            'chat', chat, 'project', project, 'project_name', project_name, 'shell', shell, 'harness', harness,
            'models', models, 'title', title, 'status', status, 'session', session,
            'started', (extract(epoch FROM started) * 1000)::bigint,
            'ended', (extract(epoch FROM ended) * 1000)::bigint,
            'input', input, 'output', output, 'cache_read', cached, 'cache_write', written,
            'reasoning', reasoning, 'spans', coalesce(spans, '[]'))
        ORDER BY started DESC, chat, shell, harness), '[]') FROM cards),
    'favorites', (SELECT coalesce(json_agg(json_build_object('role', role, 'model', model, 'sessions', sessions)
        ORDER BY role), '[]') FROM favorites),
    'panels', (SELECT coalesce(json_object_agg(panel, body), '{}') FROM (
        SELECT panel, json_build_object('total', max(total), 'items',
            json_agg(json_build_object('number', number, 'project', project_name, 'title', title) ORDER BY n)
            FILTER (WHERE n <= 5)) AS body
        FROM panels GROUP BY panel) p))
