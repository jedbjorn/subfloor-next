-- Questions an agent asks the person (`sf_question`). Asking never holds a
-- turn: a question belongs to the person's work in a project and outlives
-- the turn and the chat that asked it. `run_questions` keeps stopped
-- commands, which do hold their harness, and what was asked before this.
CREATE TABLE questions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    -- What agents and people call it: Q57.
    number bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
    -- None for server DevOps, which has no project.
    project_id uuid REFERENCES projects(id) ON DELETE CASCADE,
    owner_login text NOT NULL,
    role text NOT NULL,
    conversation_id uuid REFERENCES conversations(id) ON DELETE SET NULL,
    run_id uuid REFERENCES runs(id) ON DELETE SET NULL,
    feature_id uuid,
    -- Its place in the chat's list, which is shown in pages of ten. A chat
    -- starts a new list once nothing in the last one is open.
    list integer NOT NULL DEFAULT 1,
    position integer NOT NULL,
    topic text NOT NULL DEFAULT '',
    body text NOT NULL CHECK (body<>''),
    options jsonb NOT NULL DEFAULT '[]',
    -- The text before the agent replaced the question.
    was text,
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open','answered','deferred','withdrawn')),
    choice integer,
    comment text NOT NULL DEFAULT '',
    -- "You decide": the agent takes the choice it recommended.
    handed_back boolean NOT NULL DEFAULT false,
    -- Why the agent withdrew it.
    reason text,
    flag_id uuid REFERENCES flags(id) ON DELETE SET NULL,
    submission uuid,
    -- Reviewed work waits this long for an answer at the end of a step, and
    -- then goes on without it. The question stays open.
    due_at timestamptz,
    waited_at timestamptz,
    missed_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    changed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    closed_at timestamptz,
    CHECK ((status='open')=(closed_at IS NULL))
);
CREATE INDEX questions_open ON questions(owner_login,project_id) WHERE status='open';
CREATE INDEX questions_changed ON questions(owner_login,changed_at);
CREATE INDEX questions_chat ON questions(conversation_id,position);
CREATE INDEX questions_run ON questions(run_id);
CREATE INDEX questions_flag ON questions(flag_id) WHERE flag_id IS NOT NULL;

-- What the person sent back, one per submission and asking turn: saved
-- first, then brought to an agent.
CREATE TABLE question_answers (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    submission uuid NOT NULL,
    owner_login text NOT NULL,
    project_id uuid REFERENCES projects(id) ON DELETE CASCADE,
    role text NOT NULL,
    -- Who asked, and the chat that is woken when that turn has ended.
    asked_run uuid REFERENCES runs(id) ON DELETE SET NULL,
    conversation_id uuid REFERENCES conversations(id) ON DELETE SET NULL,
    title text NOT NULL,
    body text NOT NULL,
    items jsonb NOT NULL,
    questions uuid[] NOT NULL,
    -- A role gave it in its own words: never the person's go.
    passed_on boolean NOT NULL DEFAULT false,
    -- The turn that got it, and whether it was running already.
    run_id uuid REFERENCES runs(id) ON DELETE SET NULL,
    place text CHECK (place IN ('live','woke','read')),
    -- The step of reviewed work that got it.
    stage text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    delivered_at timestamptz,
    retry_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX question_answers_due ON question_answers(owner_login,created_at) WHERE delivered_at IS NULL;
CREATE INDEX question_answers_submission ON question_answers(submission);
CREATE INDEX question_answers_run ON question_answers(run_id);
CREATE INDEX question_answers_asked ON question_answers(asked_run) WHERE delivered_at IS NULL;

-- An open question counts only while its person may still work there.
CREATE VIEW waiting_questions AS
    SELECT q.* FROM questions q
    WHERE q.status='open' AND (EXISTS(SELECT FROM members m WHERE m.project_id=q.project_id AND m.login=q.owner_login)
        OR (q.project_id IS NULL AND q.role='OPS' AND q.owner_login='local'));

-- One question as its person reads it.
CREATE FUNCTION asked_item(q questions) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_strip_nulls(jsonb_build_object('id',q.id,'number',q.number,'project_id',q.project_id,
        'role',q.role,'conversation_id',q.conversation_id,'chat',(SELECT title FROM conversations WHERE id=q.conversation_id),
        'run_id',q.run_id,'list',q.list,'position',q.position,'topic',q.topic,'question',q.body,'options',q.options,'was',q.was,
        'status',q.status,'choice',q.choice,'comment',nullif(q.comment,''),'handed_back',nullif(q.handed_back,false),
        'reason',q.reason,'missed',CASE WHEN q.missed_at IS NOT NULL THEN true END,
        'flag',(SELECT jsonb_build_object('id',f.id,'number',n.number,'resolved',f.resolved)
            FROM flags f JOIN flag_numbers n ON n.flag_id=f.id WHERE f.id=q.flag_id),
        'delivered',CASE WHEN q.submission IS NOT NULL THEN NOT EXISTS(SELECT FROM question_answers a
            WHERE a.submission=q.submission AND a.questions @> ARRAY[q.id] AND a.delivered_at IS NULL) END,
        'created_ms',run_ms(q.created_at),'closed_ms',run_ms(q.closed_at)))
$$;

-- The answers a turn got, for its place in the chat.
CREATE FUNCTION answer_items(turn uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_agg(jsonb_build_object('id',a.id,'place',a.place,'delivered',a.delivered_at IS NOT NULL,'items',a.items,
        'created_ms',run_ms(a.created_at)) ORDER BY a.created_at)
    FROM question_answers a WHERE a.run_id=turn
$$;

-- What a turn asked: the entry in the chat that opens its questions.
CREATE FUNCTION asked_items(turn uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object('count',count(*),'open',count(*) FILTER (WHERE status='open'))
    FROM questions WHERE run_id=turn HAVING count(*)>0
$$;

-- The person's time is not the agents': the clock of reviewed work stops while
-- a stopped command waits, and while a step's end waits for an answer.
CREATE OR REPLACE FUNCTION operator_waits(assignment uuid, thread uuid) RETURNS jsonb
LANGUAGE sql STABLE STRICT AS $$
    SELECT jsonb_agg(jsonb_build_array(run_ms(since),run_ms(until),expiry) ORDER BY since)
    FROM (
        SELECT q.created_at AS since,least(q.submitted_at,q.closed_at,q.expires_at,statement_timestamp()) AS until,
            CASE WHEN q.status='pending' AND q.expires_at>statement_timestamp() THEN run_ms(q.expires_at) END AS expiry
        FROM run_questions q
        WHERE q.run_id=assignment AND q.conversation_id=thread
          AND q.created_at BETWEEN 'epoch' AND statement_timestamp()
          AND q.expires_at<=q.created_at+interval '11 minutes'
          AND CASE q.status
              WHEN 'pending' THEN q.submitted_at IS NULL AND EXISTS (SELECT FROM active_questions a WHERE a.id=q.id)
              WHEN 'expired' THEN q.submitted_at IS NULL
              WHEN 'interrupted' THEN true
              ELSE q.submitted_at IS NOT NULL END
        UNION ALL
        SELECT q.waited_at,least(q.closed_at,q.missed_at,q.due_at,statement_timestamp()),
            CASE WHEN q.status='open' AND q.missed_at IS NULL AND q.due_at>statement_timestamp()
                AND EXISTS(SELECT FROM runs r WHERE r.id=assignment AND r.status='running') THEN run_ms(q.due_at) END
        FROM questions q WHERE q.run_id=assignment AND q.waited_at<=statement_timestamp()
    ) w
$$;

-- Later steps of reviewed work also read an answer that no DEV turn has got
-- yet: the plan and the review must know what the person said.
CREATE OR REPLACE VIEW operator_updates AS
    SELECT run_id,stage,body,created_at,position,false AS decision FROM run_inputs WHERE status='accepted'
    UNION ALL
    SELECT run_id,stage,exchange,submitted_at,0,true FROM run_questions
        WHERE status='sent' AND completed AND exchange IS NOT NULL
    UNION ALL
    -- Waiting for a turn, or read by one with its own message.
    SELECT coalesce(run_id,asked_run),stage,body,created_at,0,true FROM question_answers
        WHERE place='read' OR (delivered_at IS NULL AND run_id IS NULL AND asked_run IS NOT NULL);
