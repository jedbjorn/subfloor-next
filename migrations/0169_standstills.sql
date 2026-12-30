-- A decision belongs to this occurrence, not the next stop of the same work.
CREATE TABLE standstills (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    subject uuid NOT NULL,
    kind text NOT NULL CHECK (kind ~ '[^[:space:]]'),
    run_id uuid REFERENCES runs ON DELETE CASCADE CHECK (run_id = subject),
    previous_progress text,
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    owner_login text NOT NULL,
    audience text NOT NULL CHECK (audience IN ('personal','admins','server')),
    CHECK (CASE WHEN audience='server' THEN owner_login='local' AND project_id IS NULL
                ELSE project_id IS NOT NULL END),
    href text NOT NULL CHECK (href LIKE '?_%'),
    since timestamptz NOT NULL DEFAULT clock_timestamp(),
    what text NOT NULL CHECK (what ~ '[^[:space:]]'),
    why text NOT NULL CHECK (why ~ '[^[:space:]]'),
    meanwhile text NOT NULL CHECK (meanwhile ~ '[^[:space:]]'),
    go_label text CHECK (go_label ~ '[^[:space:]]'),
    skip_label text CHECK (skip_label ~ '[^[:space:]]'),
    stop_label text CHECK (stop_label ~ '[^[:space:]]'),
    passes_at timestamptz,
    CHECK ((passes_at IS NOT NULL) <> (num_nonnulls(go_label,skip_label,stop_label)>0)),
    wait_seconds double precision CHECK (wait_seconds IS NULL OR (wait_seconds>0 AND go_label IS NOT NULL)),
    state text NOT NULL DEFAULT 'open' CHECK (state IN ('open','answered','closed')),
    answer text CHECK (CASE answer WHEN 'go' THEN go_label IS NOT NULL
        WHEN 'skip' THEN skip_label IS NOT NULL WHEN 'stop' THEN stop_label IS NOT NULL
        ELSE answer IS NULL END),
    answered_by text,
    answered_at timestamptz,
    applied_at timestamptz,
    CHECK (CASE WHEN state='answered' THEN num_nonnulls(answer,answered_by,answered_at)=3
                ELSE num_nonnulls(answer,answered_by,answered_at,applied_at)=0 END)
);
CREATE UNIQUE INDEX standstill_open ON standstills(subject,kind) WHERE state='open';
CREATE INDEX standstill_inbox ON standstills(owner_login,project_id) WHERE state='open';
CREATE INDEX standstill_answers ON standstills(subject,kind,answered_at DESC) WHERE state='answered';

-- Resolve the audience at read time, for both counts and decisions.
CREATE VIEW standstill_readers AS
    SELECT s.id,m.login,s.state FROM standstills s JOIN members m ON m.project_id=s.project_id
        AND (m.login=s.owner_login OR (s.audience='admins' AND m.role='admin'))
    UNION ALL
    SELECT id,owner_login,state FROM standstills WHERE audience='server';

CREATE FUNCTION standstill_line(s standstills) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT s.what || ' · ' || to_char(s.since AT TIME ZONE 'UTC','HH24:MI') || ' UTC'
$$;
