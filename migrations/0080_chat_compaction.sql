-- Chat compaction, after v1 (Feature #95). The harness compacts; the host
-- passes the limit at launch, asks for a compaction between turns, before a
-- large idle chat's prompt cache expires, or when the operator presses
-- Compact, and records what happened. The numbers live in src/compaction.rs.

-- Cache writes are billed separately from cache reads and uncached input.
ALTER TABLE model_usage
    ADD COLUMN cache_write_input_tokens bigint CHECK (cache_write_input_tokens >= 0);

-- Each chat's latest context reading: the input side of its last top-level
-- model request, as the harness reported it, and when its model last
-- answered (the prompt cache clock).
CREATE TABLE chat_context (
    conversation_id uuid PRIMARY KEY REFERENCES conversations ON DELETE CASCADE,
    provider text NOT NULL,
    model text NOT NULL DEFAULT '',
    context_tokens bigint CHECK (context_tokens >= 0),
    cached_tokens bigint CHECK (cached_tokens >= 0),
    cache_write_tokens bigint CHECK (cache_write_tokens >= 0),
    context_window bigint CHECK (context_window > 0),
    measured_at timestamptz,
    model_activity_at timestamptz
);

-- The window each model reported, so a new chat on a known model gets the
-- right compaction limit on its first turn.
CREATE TABLE context_windows (
    provider text NOT NULL,
    model text NOT NULL,
    context_window bigint NOT NULL CHECK (context_window > 0),
    seen_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (provider, model)
);

-- One row per compaction: one the host asked for (manual, idle, or the
-- automatic between-turn backstop) or one the harness made by itself during
-- a turn (automatic, recorded already done).
CREATE TABLE chat_compactions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    conversation_id uuid NOT NULL REFERENCES conversations ON DELETE CASCADE,
    cause text NOT NULL CHECK (cause IN ('automatic','idle','manual')),
    status text NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued','running','done','failed','skipped','cancelled')),
    provider text NOT NULL,
    model text,
    -- The turn whose session this compacts; for a harness compaction, the
    -- turn it happened in.
    run_id uuid REFERENCES runs ON DELETE SET NULL,
    requested_by text,
    -- For an idle compaction: the model activity it follows, so one idle
    -- period asks once.
    activity_at timestamptz,
    tokens_before bigint CHECK (tokens_before >= 0),
    tokens_after bigint CHECK (tokens_after >= 0),
    input_tokens bigint CHECK (input_tokens >= 0),
    cached_input_tokens bigint CHECK (cached_input_tokens >= 0),
    cache_write_input_tokens bigint CHECK (cache_write_input_tokens >= 0),
    output_tokens bigint CHECK (output_tokens >= 0),
    detail text NOT NULL DEFAULT '' CHECK (char_length(detail) <= 300),
    created_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz
);
CREATE INDEX chat_compactions_chat ON chat_compactions(conversation_id, created_at DESC);
CREATE UNIQUE INDEX one_pending_compaction ON chat_compactions(conversation_id)
    WHERE status IN ('queued','running');
CREATE UNIQUE INDEX one_idle_compaction ON chat_compactions(conversation_id, activity_at)
    WHERE cause = 'idle';
