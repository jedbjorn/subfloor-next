-- A new chat picks up where the person's last chat with that role stopped
-- (src/position.rs). The last chat closes out in one hidden turn in its own
-- session, which writes the current state: a position with record numbers.

-- A chat's note: written again each time, never added to. Only the last
-- chat's is read, and only while it covers that chat's latest turn and the
-- person's membership is the same.
CREATE TABLE current_states (
    conversation_id uuid PRIMARY KEY REFERENCES conversations ON DELETE CASCADE,
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    grant_id uuid NOT NULL,
    -- Empty: nothing was in hand.
    body text NOT NULL CHECK (char_length(body) <= 800),
    written_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX current_states_run ON current_states(run_id);

-- One row per hidden closing turn. Never a turn of the chat: chat pages,
-- history and "latest turn" checks read runs only.
CREATE TABLE chat_closings (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    conversation_id uuid NOT NULL REFERENCES conversations ON DELETE CASCADE,
    -- 'new': the person pressed New chat. 'idle': the chat went quiet and its
    -- prompt cache is about to expire.
    cause text NOT NULL CHECK (cause IN ('new','idle')),
    status text NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued','running','done','failed','skipped')),
    -- The chat's latest turn when it started: what the note covers.
    run_id uuid REFERENCES runs ON DELETE SET NULL,
    input_tokens bigint CHECK (input_tokens >= 0),
    cached_input_tokens bigint CHECK (cached_input_tokens >= 0),
    cache_write_input_tokens bigint CHECK (cache_write_input_tokens >= 0),
    output_tokens bigint CHECK (output_tokens >= 0),
    detail text NOT NULL DEFAULT '' CHECK (char_length(detail) <= 300),
    created_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz
);
CREATE INDEX chat_closings_chat ON chat_closings(conversation_id, created_at DESC);
CREATE INDEX chat_closings_run ON chat_closings(run_id) WHERE run_id IS NOT NULL;
CREATE UNIQUE INDEX one_pending_closing ON chat_closings(conversation_id)
    WHERE status IN ('queued','running');

-- A new chat that started before the last one had written its note, and the
-- chat it still waits for. The row goes when the note is handed over.
CREATE TABLE chat_openings (
    conversation_id uuid PRIMARY KEY REFERENCES conversations ON DELETE CASCADE,
    previous uuid NOT NULL REFERENCES conversations ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX chat_openings_previous ON chat_openings(previous);

-- The scheduler asks every few seconds which chats have gone quiet.
CREATE INDEX chat_context_activity ON chat_context(model_activity_at);
