CREATE TABLE model_presets (
    login text REFERENCES operators ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('DEV','ADM','REV','PLN')),
    workload text NOT NULL CHECK (workload IN ('big','medium','quick','question')),
    provider text NOT NULL DEFAULT 'codex' CHECK (provider IN ('codex','claude')),
    model text,
    effort text,
    PRIMARY KEY (login, role, workload)
);

-- Store the request when the run enters the queue. An omitted model or effort
-- lets the CLI choose. It does not imply a particular model was actually used.
ALTER TABLE runs
    ADD COLUMN workload text,
    ADD COLUMN provider text NOT NULL DEFAULT 'codex' CHECK (provider IN ('codex','claude')),
    ADD COLUMN model text,
    ADD COLUMN effort text,
    ADD COLUMN model_override boolean NOT NULL DEFAULT false;

CREATE TABLE model_usage (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    model text,
    effort text,
    input_tokens bigint,
    cached_input_tokens bigint,
    output_tokens bigint,
    reasoning_output_tokens bigint
);

-- Only the host operator can request or see this sanitized app-server reading.
ALTER TABLE operators
    ADD COLUMN codex_cache jsonb,
    ADD COLUMN codex_checked_at timestamptz;
