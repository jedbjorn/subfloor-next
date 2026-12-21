-- Research runs: one asynchronous, daemon-owned child run per brief. Private
-- to the login that started it. Page bodies are never stored; `calls` keeps
-- queries and URLs, `sources` the host-built source list.
ALTER TABLE operators ADD COLUMN research_seq bigint NOT NULL DEFAULT 0,
    -- The caller's research lead. NULL is Automatic.
    ADD COLUMN research_choice jsonb
        CHECK (research_choice IS NULL OR jsonb_typeof(research_choice) = 'object');

CREATE TABLE research_runs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    login text NOT NULL REFERENCES operators,
    -- Per-login number shown as "Research #N".
    seq bigint NOT NULL,
    project_id uuid REFERENCES projects ON DELETE SET NULL,
    conversation_id uuid REFERENCES conversations ON DELETE SET NULL,
    -- The lead turn that asked for it (research tool), if any.
    parent_run_id uuid REFERENCES runs ON DELETE SET NULL,
    -- The earlier research this follows up.
    parent_id uuid REFERENCES research_runs ON DELETE SET NULL,
    request_key text NOT NULL UNIQUE CHECK (length(request_key) BETWEEN 1 AND 200),
    question text NOT NULL CHECK (length(question) BETWEEN 1 AND 1024),
    context text NOT NULL DEFAULT '' CHECK (length(context) <= 4096),
    -- {id, provider, requested, model, effort}
    lead jsonb,
    mode text NOT NULL CHECK (mode IN ('native','client')),
    backend text NOT NULL CHECK (backend IN ('native','ollama','brave','tavily')),
    status text NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued','running','complete','failed','cancelled')),
    failure text CHECK (failure IN ('interrupted','no_lead','lead_unavailable','member',
        'key_missing','key_rejected','vault_locked','posture','budget','timeout','empty',
        'harness')),
    cancel_requested boolean NOT NULL DEFAULT false,
    searches integer NOT NULL DEFAULT 0,
    fetches integer NOT NULL DEFAULT 0,
    text_bytes bigint NOT NULL DEFAULT 0,
    egress_bytes bigint NOT NULL DEFAULT 0,
    input_tokens bigint,
    output_tokens bigint,
    report text CHECK (length(report) <= 65536),
    sources jsonb NOT NULL DEFAULT '[]',
    calls jsonb NOT NULL DEFAULT '[]',
    hosts jsonb NOT NULL DEFAULT '[]',
    created_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz,
    UNIQUE (login, seq),
    CHECK ((status = 'failed') = (failure IS NOT NULL))
);
CREATE INDEX research_by_login ON research_runs (login, created_at DESC);
CREATE INDEX research_waiting ON research_runs (created_at) WHERE status IN ('queued','running');
