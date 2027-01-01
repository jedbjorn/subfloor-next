-- What waits for a person, in one place. Every list, count and badge reads
-- this (src/checkin.rs, src/api.rs, src/attention.rs): a new kind is added
-- here and nowhere else. One row is one thing, for one person who may see it.
--   you     it does not go on without this person: a question, an approval
--   stop    it failed or stopped, and nothing later took its place
--   notice  it has its own place, outside Check in's questions
-- `own`: it is in this person's own chat, not one they administer.

CREATE INDEX pull_requests_open ON pull_requests(project_id) WHERE state='open';
CREATE INDEX work_items_unit_run ON work_items(unit_run) WHERE unit_run IS NOT NULL;
CREATE INDEX role_messages_stopped ON role_messages(thread_id,created_at)
    WHERE held IS NOT NULL AND delivered_run IS NULL AND NOT set_aside;

-- Who may see a finding: the person whose vault entry it is, the owner for
-- one without a project, else its admins and the members it was seen for.
CREATE FUNCTION exposure_visible(f exposure_findings, reader text) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN f.entry_id IS NOT NULL THEN coalesce(f.entry_owner,'local')=reader
        WHEN f.project_id IS NULL THEN reader='local'
        ELSE EXISTS(SELECT FROM members m WHERE m.project_id=f.project_id AND m.login=reader
            AND (m.role='admin' OR reader=ANY(f.seen_by))) END
$$;

-- As in 0180. `reserve`: a hold at a usage limit that only the person lifts.
-- It stays until they do; what merely stopped leaves after a day.
-- OFFSET 0: the newer turn is looked up per chat, never by joining all turns.
CREATE OR REPLACE VIEW check_in AS
    SELECT c.owner_login,c.project_id,c.id AS conversation_id,c.title,c.role,
           r.id,r.kind,r.status,r.progress,r.question,r.cancel_requested,
           coalesce(r.finished_at,r.started_at,r.created_at) AS updated_at,
           (r.status='blocked' AND r.reserve_held AND r.question IS NULL) AS reserve,
           (r.limited->>'choice'='close' OR r.resume_at IS NOT NULL) IS TRUE AS paused,
           r.sprint_item,r.sprint_run
    FROM conversations c JOIN runs r ON r.conversation_id=c.id
    LEFT JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE (m.login IS NOT NULL OR (c.project_id IS NULL AND c.role='OPS' AND c.owner_login='local'))
      AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=c.id AND newer.live_drive IS NULL
              AND (newer.created_at,newer.id)>(r.created_at,r.id) OFFSET 0)
      AND NOT r.question_set_aside
      AND (r.status IN ('queued','running') OR r.question IS NOT NULL
           OR (r.status IN ('blocked','failed') AND NOT r.cancel_requested
               AND r.question IS NULL AND ((r.status='blocked' AND r.reserve_held) OR r.finished_at>now()-interval '24 hours')
               AND r.issue_dismissed IS DISTINCT FROM r.finished_at));

CREATE VIEW waiting AS
    SELECT 'you'::text AS level,owner_login AS login,project_id,conversation_id,run_id,role,'question'::text AS kind,
           'question'::text AS detail,id::text AS source,created_at,true AS own
    FROM waiting_questions
    UNION ALL
    -- A command that holds its turn.
    SELECT 'you',q.owner_login,q.project_id,q.conversation_id,q.run_id,l.role,'command','command',l.id::text,l.created_at,true
    FROM pending_questions q JOIN run_questions l ON l.id=q.id
    UNION ALL
    -- The latest turn of a chat, read once: it stopped to ask, holds at a
    -- usage limit, or failed or stopped in the last day. One that merely
    -- stopped is left out when a fresh check, a replacement unit or a linked
    -- sprint goes on with it elsewhere.
    SELECT CASE WHEN i.question IS NOT NULL OR i.reserve THEN 'you' ELSE 'stop' END,
           i.owner_login,i.project_id,i.conversation_id,i.id,i.role,
           CASE WHEN i.question IS NOT NULL THEN 'stopped' WHEN i.reserve THEN 'reserve' ELSE 'stop' END,
           CASE WHEN i.question IS NOT NULL THEN 'question' WHEN i.reserve THEN 'reserve'
                WHEN i.paused THEN 'paused' ELSE i.status END,i.id::text,i.updated_at,true
    FROM check_in i
    WHERE CASE WHEN i.question IS NOT NULL THEN NOT EXISTS(SELECT FROM pending_questions q WHERE q.run_id=i.id)
        WHEN i.reserve THEN true
        ELSE i.status IN ('failed','blocked')
          AND NOT EXISTS(SELECT FROM acceptance_checks a WHERE a.run_id=i.id AND a.login=i.owner_login
                         AND a.created_at>i.updated_at)
          AND NOT EXISTS(SELECT FROM work_items w WHERE w.id=i.sprint_item AND w.unit_run<>i.id)
          AND NOT EXISTS(SELECT FROM runs s WHERE s.id=i.sprint_run AND s.status='verified')
          AND NOT EXISTS(SELECT FROM runs n JOIN conversations nc ON nc.id=n.conversation_id
                         WHERE n.kind='sprint' AND n.sprint_run IS NULL AND n.delivery#>>'{linked,run}'=i.id::text
                           AND nc.project_id=i.project_id AND nc.owner_login=i.owner_login) END
    UNION ALL
    SELECT 'you',login,project_id,conversation_id,run_id,role,'launch','launch',run_id::text,created_at,true FROM waiting_launches
    UNION ALL
    SELECT 'you',k.login,k.project_id,k.conversation_id,k.run_id,c.role,'card','card',k.run_id::text,k.created_at,true
    FROM waiting_cards k JOIN conversations c ON c.id=k.conversation_id
    UNION ALL
    -- Finished work, or an earlier sprint's approved unit, that nobody allowed
    -- to merge yet: for whoever's chat it is and for the project's admins.
    SELECT 'you',m.login,p.project_id,c.id,r.id,c.role,'merge',
           CASE WHEN p.merge_wait IN ('approval','blocked','overlaps','answered')
                THEN 'merge_'||p.merge_wait ELSE 'merge' END,r.id::text,p.updated_at,c.owner_login=m.login
    FROM pull_requests p JOIN runs r ON r.id=p.run_id JOIN conversations c ON c.id=r.conversation_id
    JOIN members m ON m.project_id=p.project_id AND (m.role='admin' OR m.login=c.owner_login)
    LEFT JOIN work_items u ON u.unit_run=r.id
    WHERE p.state='open' AND NOT EXISTS(SELECT FROM merges x WHERE x.pull_request=p.id)
      AND (p.merge_wait IN ('approval','blocked')
        OR (p.merge_wait IN ('overlaps','answered') AND NOT EXISTS(SELECT FROM merge_word(p) g WHERE g.pr_id=p.id))
        OR (((r.status='running' AND NOT r.cancel_requested AND r.delivery->>'stage'='merging')
            OR (r.status='verified' AND EXISTS(SELECT FROM runs s WHERE s.id=u.run_id
                AND s.status IN ('running','blocked') AND NOT s.cancel_requested)))
            AND NOT EXISTS(SELECT FROM merge_word(p))))
    UNION ALL
    -- Work the secret check kept from GitHub, until later work in its chat.
    SELECT 'you',m.login,x.project_id,c.id,r.id,c.role,'refusal','refusal',x.id::text,x.created_at,c.owner_login=m.login
    FROM github_refusals x JOIN runs r ON r.id=x.run_id JOIN conversations c ON c.id=r.conversation_id
    JOIN members m ON m.project_id=x.project_id AND (m.role='admin' OR m.login=c.owner_login)
    WHERE NOT EXISTS(SELECT FROM runs l WHERE l.conversation_id=c.id AND l.kind<>'ask' AND l.created_at>r.created_at)
    UNION ALL
    -- A thread between roles that woke no one and that no turn has read.
    SELECT 'you',threads.* FROM (SELECT DISTINCT ON (l.login,m.thread_id)
            l.login,coalesce(m.from_project,m.to_project),m.to_conversation,NULL::uuid,m.to_role,'message','message',
            m.thread_id::text,m.created_at,false
        FROM role_messages m JOIN conversations f ON f.id=m.from_conversation
        CROSS JOIN LATERAL (SELECT f.owner_login AS login UNION SELECT m.owner_login) l
        WHERE m.held IN ('hops','hourly','failed') AND m.delivered_run IS NULL AND NOT m.set_aside
          AND role_message_visible(m.id,l.login)
        ORDER BY l.login,m.thread_id,m.created_at DESC) threads
    UNION ALL
    SELECT 'you',a.login,s.project_id,NULL,s.run_id,NULL,'standstill','standstill',s.id::text,s.since,s.owner_login=a.login
    FROM standstill_readers a JOIN standstills s ON s.id=a.id WHERE a.state='open' AND s.state='open'
    UNION ALL
    -- A job no agent takes up any more. An Ask can retry it on a later turn;
    -- a parallel job is no retry.
    SELECT 'stop',j.owner_login,j.project_id,r.conversation_id,j.source_run,NULL,'job','job','job-'||j.id,j.created_at,true
    FROM background_jobs j JOIN members m ON m.project_id=j.project_id AND m.login=j.owner_login
    LEFT JOIN runs r ON r.id=j.source_run
    WHERE j.finished_at>now()-interval '24 hours' AND j.state IN ('failed','timed_out','lost')
      AND coalesce(r.job_wake,'off') IN ('off','skipped')
      AND NOT EXISTS(SELECT FROM background_jobs n JOIN runs t ON t.id=n.source_run
          WHERE n.project_id=j.project_id AND n.owner_login=j.owner_login
            AND n.label=j.label AND n.id>j.id AND n.created_at>=j.finished_at
            AND t.conversation_id=r.conversation_id AND (r.kind='ask' OR t.id=r.id))
      AND NOT EXISTS(SELECT FROM runs n WHERE r.kind IN ('build','sprint') AND n.kind=r.kind
          AND n.conversation_id=r.conversation_id AND n.sprint_item IS NOT DISTINCT FROM r.sprint_item
          AND n.id<>r.id AND n.created_at>=j.finished_at)
      AND (r.status='verified' AND r.finished_at>=j.finished_at) IS NOT TRUE
    UNION ALL
    SELECT 'stop',a.login,a.project_id,c.id,a.run_id,NULL,'check','check','check-'||a.id,a.created_at,true
    FROM acceptance_checks a JOIN members m ON m.project_id=a.project_id AND m.login=a.login
    JOIN runs r ON r.id=a.run_id
    JOIN conversations c ON c.id=r.conversation_id AND c.project_id=a.project_id AND c.owner_login=a.login
    WHERE a.status IN ('failed','blocked') AND NOT a.cancel_requested AND a.finished_at>now()-interval '24 hours'
      AND NOT EXISTS(SELECT FROM acceptance_checks newer WHERE newer.run_id=a.run_id
          AND newer.login=a.login AND (newer.created_at,newer.id)>(a.created_at,a.id))
    UNION ALL
    -- A secret an agent saw. Someone outside the project is not told which.
    SELECT 'notice',l.login,CASE WHEN l.login='local' OR EXISTS(SELECT FROM members m
               WHERE m.project_id=f.project_id AND m.login=l.login) THEN f.project_id END,
           NULL,NULL,NULL,'exposure','exposure',f.id::text,f.first_seen,false
    FROM exposure_findings f CROSS JOIN operators l WHERE f.status='open' AND exposure_visible(f,l.login)
    UNION ALL
    -- A connection DevOps wants the server to make.
    SELECT 'notice','local',NULL,NULL,run_id,'OPS','trust','trust',id::text,created_at,false
    FROM trusted_devices WHERE state='pending';

-- What does not go on without this person.
CREATE VIEW waiting_you AS
    SELECT login,project_id,conversation_id,run_id,role,kind,detail,source,created_at,own
    FROM waiting WHERE level='you';

-- The same, as the marks of this person's own project chats show it.
CREATE OR REPLACE VIEW chat_actions AS
    SELECT login AS owner_login,project_id,conversation_id,run_id,role,detail,source::uuid AS source_id,created_at
    FROM waiting_you
    WHERE own AND project_id IS NOT NULL AND role<>'OPS'
      AND kind IN ('question','command','stopped','reserve','launch','card','merge','refusal');

-- What an agent has not heard yet comes to its chat in one way (src/inbox.rs).
-- Every kind of news keeps its own table and names the turn that has it. That
-- is its receipt, by one rule for all: news is open while no turn has it, and
-- again when that turn ended before its agent began. `again`: the same turn
-- starts over, and its agent has no session that heard it.
-- DevOps has no session and no first word on record: it heard what it answered
-- or acted on.
CREATE VIEW unbegun_turns AS
    SELECT id FROM runs WHERE status IN ('failed','cancelled','blocked') AND resume_at IS NULL AND delivery IS NULL
        AND session_id IS NULL AND answer='' AND NOT began AND NOT setup_taken;
CREATE INDEX runs_unbegun ON runs(id) WHERE status IN ('failed','cancelled','blocked') AND resume_at IS NULL
    AND delivery IS NULL AND session_id IS NULL AND answer='' AND NOT began AND NOT setup_taken;
CREATE FUNCTION unheard(holder uuid, reader uuid, again boolean) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT holder IS NULL OR CASE WHEN holder=reader THEN again
        ELSE EXISTS(SELECT FROM unbegun_turns WHERE id=holder) END
$$;

-- A note to an agent was deleted when it was read: lost, if the turn was cut.
ALTER TABLE agent_notes ADD COLUMN run_id uuid REFERENCES runs ON DELETE CASCADE;

-- How a release comes out is news for the chat that started it. `news`
-- 'wakes' starts a turn there: it stopped, or it needs a person. 'waits' comes
-- with the next turn: it is published, which asks nothing of the agent.
-- Null: nothing to tell.
ALTER TABLE releases ADD COLUMN news text CHECK (news IN ('wakes','waits')),
    ADD COLUMN told_run uuid REFERENCES runs ON DELETE SET NULL;
CREATE INDEX releases_news ON releases(conversation_id) WHERE news IS NOT NULL;
CREATE FUNCTION release_news() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    -- One the person stopped is no news, unless it came out all the same. Its
    -- end clears the request to stop in the same update.
    NEW.news := CASE WHEN NEW.status='published' THEN 'waits' WHEN OLD.cancel_requested OR NEW.cancel_requested THEN NULL
        WHEN NEW.status IN ('failed','held') THEN 'wakes' END;
    NEW.told_run := NULL;
    RETURN NEW;
END $$;
CREATE TRIGGER release_news BEFORE UPDATE OF status ON releases FOR EACH ROW
    WHEN (OLD.status IS DISTINCT FROM NEW.status) EXECUTE FUNCTION release_news();
-- The turn that a release's end started: it counts as the chat's own work
-- going on, like a job's follow-up.
ALTER TABLE runs ADD COLUMN release_news uuid REFERENCES releases ON DELETE SET NULL;
CREATE INDEX runs_release_news ON runs(release_news) WHERE release_news IS NOT NULL;

-- The chat a role message is for: the one it names, else the role's latest.
-- Null when the role has no chat yet.
CREATE FUNCTION message_chat(m role_messages) RETURNS uuid LANGUAGE sql STABLE AS $$
    SELECT coalesce(m.to_conversation,(SELECT c.id FROM conversations c
        WHERE c.owner_login=m.owner_login AND c.role=m.to_role AND c.project_id IS NOT DISTINCT FROM m.to_project
          AND (m.to_role='OPS' OR m.to_seat IS NULL OR c.lane=m.to_seat)
          AND (c.closed_at IS NULL OR (c.auto_close AND m.to_role<>'OPS'))
        ORDER BY c.updated_at DESC,c.id DESC LIMIT 1))
$$;

-- Does this turn carry the person's own word? ADM and DevOps may do more with
-- it (src/environments/operations.rs). The owner's answer to DevOps is such a
-- word, also where a message started the turn that asked.
CREATE FUNCTION persons_word(turn uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT (c.role<>'ADM' OR r.role_message IS NULL)
        AND NOT EXISTS(SELECT FROM ops_requests q WHERE q.run_id=r.id AND q.started_by<>'owner')
    FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=turn
$$;

-- Does this turn also do what other roles ask? An Ask does. With ADM and
-- DevOps a request never comes beside the person's word: it waits for a turn
-- of its own, or comes with another message's.
CREATE FUNCTION takes_requests(turn uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT r.kind='ask' AND r.delivery IS NULL AND (c.role NOT IN ('ADM','OPS')
        OR (r.role_message IS NOT NULL AND NOT persons_word(r.id)))
    FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=turn
$$;

-- The news that starts a turn in its chat once no other runs there. `rank`
-- says what the turn is for when several wait: it is started for the first
-- and reads the rest.
CREATE VIEW waking_news AS
    SELECT 'answer'::text AS kind,1 AS rank,a.id,a.conversation_id AS chat,a.created_at
    FROM question_answers a
    WHERE a.delivered_at IS NULL AND a.run_id IS NULL AND a.retry_at<=now()
      AND role_open(a.project_id,a.role,a.owner_login)
      -- Work that is not over takes its answers itself, also while it is
      -- paused at a limit or after its review rounds.
      AND NOT EXISTS(SELECT FROM runs r WHERE r.id=a.asked_run AND r.conversation_id=a.conversation_id
          AND NOT r.cancel_requested AND (r.status IN ('queued','running') OR (r.status='blocked'
              AND (r.resume_at IS NOT NULL OR r.delivery->>'stage' IN ('limited','escalated')))))
    UNION ALL
    SELECT 'jobs',2,r.id,r.conversation_id,r.created_at
    FROM runs r WHERE r.job_wake='pending' AND r.job_follow_up
      -- One that stands still may never end: its agent looks, once.
      AND NOT EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id AND (j.state='queued'
          OR (j.state='running' AND j.trouble IS DISTINCT FROM 'stalled')))
      AND (NOT EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id AND j.state='running')
          OR EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id
              AND CASE j.state WHEN 'running' THEN NOT j.trouble_read ELSE NOT j.result_read END))
    UNION ALL
    SELECT 'release',3,v.id,c.id,v.finished_at
    FROM releases v JOIN conversations c ON c.id=v.conversation_id AND c.project_id=v.project_id AND c.closed_at IS NULL
    JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE v.news='wakes'
    UNION ALL
    SELECT 'message',4,m.id,message_chat(m),m.created_at
    FROM role_messages m
    WHERE m.wake AND m.held IS NULL AND m.woke_run IS NULL
      -- `unheard`, as a set: this is read all the time.
      AND (m.delivered_run IS NULL OR m.delivered_run IN (SELECT id FROM unbegun_turns))
      AND (m.retry_at IS NULL OR m.retry_at<=now());

-- As in 0164: a request another turn read is no longer on its way, and the
-- release that stopped is.
CREATE OR REPLACE FUNCTION chat_in_use(chat uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    WITH direct AS MATERIALIZED (SELECT id FROM runs WHERE conversation_id=chat),
    work AS MATERIALIZED (
        SELECT id FROM direct
        UNION ALL SELECT id FROM runs WHERE sprint_run IN (SELECT id FROM direct)
        UNION ALL SELECT launched_run FROM launch_proposals
            WHERE run_id IN (SELECT id FROM direct) AND launched_run IS NOT NULL
    ), turns AS MATERIALIZED (
        SELECT id FROM work
        UNION ALL SELECT id FROM runs WHERE parent_run IN (SELECT id FROM work)
        UNION ALL SELECT id FROM runs WHERE mini_return IN (SELECT id FROM work)
    )
    SELECT EXISTS(SELECT FROM turns t JOIN runs r USING(id)
                  WHERE r.status IN ('queued','running') OR r.job_wake='pending'
                  OR (r.status='blocked' AND NOT r.cancel_requested AND
                     (r.resume_at IS NOT NULL OR r.delivery->>'stage' IN ('limited','escalated'))))
        OR EXISTS(SELECT FROM chat_actions WHERE conversation_id=chat AND detail='reserve')
        OR EXISTS(SELECT FROM run_inputs WHERE run_id IN (SELECT id FROM turns) AND status IN ('pending','sending'))
        OR EXISTS(SELECT FROM background_jobs WHERE source_run IN (SELECT id FROM turns)
                  AND state IN ('queued','running'))
        OR EXISTS(SELECT FROM subagent_activity WHERE work_id IN (SELECT id FROM turns) AND outstanding>0)
        OR EXISTS(SELECT FROM acceptance_checks WHERE run_id IN (SELECT id FROM turns)
                  AND status IN ('queued','running'))
        OR EXISTS(SELECT FROM box_leases WHERE run_id IN (SELECT id FROM turns))
        OR EXISTS(SELECT FROM question_answers WHERE conversation_id=chat AND delivered_at IS NULL)
        OR EXISTS(SELECT FROM role_messages WHERE wake AND woke_run IS NULL AND held IS NULL
                  AND (to_conversation=chat OR from_conversation=chat) AND unheard(delivered_run,NULL,false))
        OR EXISTS(SELECT FROM chat_compactions WHERE conversation_id=chat AND status IN ('queued','running'))
        OR EXISTS(SELECT FROM chat_closings WHERE conversation_id=chat AND status IN ('queued','running'))
        OR EXISTS(SELECT FROM releases WHERE conversation_id=chat AND news='wakes')
$$;
