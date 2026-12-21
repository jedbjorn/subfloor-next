-- Each eligible provider invocation opens its own input window. A native
-- request belongs to that window only, even when the session is resumed.
ALTER TABLE runs ADD COLUMN input_invocation uuid;

CREATE TABLE run_questions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    conversation_id uuid NOT NULL,
    grant_id uuid NOT NULL,
    role text NOT NULL,
    provider text NOT NULL,
    stage text,
    round integer,
    unit integer,
    invocation uuid NOT NULL,
    session_key bytea NOT NULL,
    request_key bytea NOT NULL,
    fields jsonb NOT NULL,
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending','submitted','sent','skipped','expired','interrupted')),
    created_at timestamptz NOT NULL DEFAULT statement_timestamp(),
    expires_at timestamptz NOT NULL,
    submission_id uuid,
    answers jsonb,
    submitted_at timestamptz,
    sent_at timestamptz,
    closed_at timestamptz,
    -- Only a successful invocation promotes a written answer to history.
    exchange text,
    completed boolean NOT NULL DEFAULT false,
    UNIQUE (invocation, request_key),
    UNIQUE (run_id, submission_id),
    CHECK (expires_at > created_at),
    CHECK ((status IN ('pending','submitted')) = (closed_at IS NULL))
);
CREATE INDEX question_history ON run_questions(run_id,created_at);
CREATE UNIQUE INDEX one_open_question ON run_questions(run_id) WHERE closed_at IS NULL;

CREATE FUNCTION question_info(q run_questions) RETURNS jsonb LANGUAGE sql IMMUTABLE AS $$
    SELECT jsonb_build_object('id',q.id,'run_id',q.run_id,'role',q.role,'provider',q.provider,
        'stage',q.stage,'round',q.round,'unit',q.unit,'status',q.status,'fields',q.fields,
        'answers',q.answers,'created_ms',run_ms(q.created_at),'expires_ms',run_ms(q.expires_at),
        'submitted_ms',run_ms(q.submitted_at),'sent_ms',run_ms(q.sent_at))
$$;

-- Use the current DEV route, which can differ between work units or repairs.
CREATE VIEW question_turns AS
    SELECT r.id AS run_id,c.id AS conversation_id,c.owner_login,c.role,c.project_id,m.grant_id,
        r.input_invocation AS invocation,r.started_at,
        (r.delivery->>'timeout_seconds')::bigint AS timeout_seconds,
        r.delivery->>'stage' AS stage,jsonb_array_length(r.delivery->'rounds')+1 AS round,
        (r.delivery->>'active_unit')::int AS unit,
        CASE WHEN r.delivery->>'stage'='repair' THEN r.delivery#>>'{repairer,provider}'
             WHEN r.delivery->>'active_unit' IS NOT NULL THEN
                (r.delivery->'units'->((r.delivery->>'active_unit')::int-1))#>>'{developer,provider}'
             ELSE r.provider END AS provider
    FROM runs r JOIN conversations c ON r.conversation_id=c.id
    JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE r.status='running' AND r.input_open AND r.input_invocation IS NOT NULL
      AND NOT r.cancel_requested AND r.job_parent IS NULL AND r.setup_grant IS NULL
      AND (r.delivery IS NULL OR r.delivery->>'stage' IN ('development','repair'))
      AND r.delivery->>'maintenance_base' IS NULL;

CREATE VIEW active_questions AS
    SELECT q.id,t.owner_login,t.project_id,q.run_id,q.conversation_id,q.expires_at,
        q.status,q.fields#>>'{0,question}' AS question
    FROM run_questions q JOIN question_turns t ON t.run_id=q.run_id
        AND q.invocation=t.invocation AND q.conversation_id=t.conversation_id
        AND q.grant_id=t.grant_id AND q.role=t.role AND q.provider=t.provider
        AND q.stage IS NOT DISTINCT FROM t.stage
        AND q.round IS NOT DISTINCT FROM t.round
        AND q.unit IS NOT DISTINCT FROM t.unit
    WHERE q.closed_at IS NULL;

CREATE VIEW pending_questions AS SELECT * FROM active_questions
    WHERE status='pending' AND expires_at>statement_timestamp();

-- Includes the existing restart recovery, cancellation and adapter shutdown.
CREATE FUNCTION close_live_questions() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE run_questions SET status='interrupted',closed_at=clock_timestamp()
        WHERE run_id=NEW.id AND closed_at IS NULL;
    RETURN NULL;
END $$;
CREATE TRIGGER end_questions AFTER UPDATE OF status,input_open,cancel_requested ON runs
    FOR EACH ROW WHEN (OLD.input_open AND NOT NEW.input_open)
    EXECUTE FUNCTION close_live_questions();

-- Handoffs use one chronological list. Never transfer tools, unselected
-- options, skipped prompts or a submission whose delivery was ambiguous.
CREATE VIEW operator_updates AS
    SELECT run_id,stage,body,created_at,position,false AS decision FROM run_inputs WHERE status='accepted'
    UNION ALL
    SELECT run_id,stage,exchange,submitted_at,0,true FROM run_questions
        WHERE status='sent' AND completed AND exchange IS NOT NULL;
