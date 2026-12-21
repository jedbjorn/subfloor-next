-- Owner-only token vault. Values are sealed with a key file outside the
-- database; a dump holds ciphertext, names, notes and integrated last-4 hints.
CREATE TABLE vault_keys (
    id smallint PRIMARY KEY CHECK (id = 1),
    key_id bytea NOT NULL,                       -- binds this database to one key file
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE vault_entries (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid REFERENCES projects ON DELETE CASCADE,   -- NULL = global
    kind text NOT NULL CHECK (kind IN ('openai','anthropic','deepseek','ollama-cloud',
        'openai-compatible','github','cloudflare','custom')),
    name text NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    note text NOT NULL DEFAULT '' CHECK (length(note) <= 2000),
    alias text,                                   -- only openai-compatible
    base_url text,                                -- only openai-compatible; bound into the sealed value
    models text[] NOT NULL DEFAULT '{}',          -- AI kinds, global entries only
    sealed bytea,                                 -- nonce || ciphertext || tag; NULL after a key reset
    previous bytea,                               -- kept for the scrubber's grace window
    previous_until timestamptz,
    previous_hint text,
    hint text,                                    -- last 4 characters, integrated kinds only
    fingerprint text NOT NULL,                    -- keyed HMAC prefix, useless without the key file
    version int NOT NULL DEFAULT 1 CHECK (version >= 1),   -- value version, bound into the sealed value
    revision int NOT NULL DEFAULT 1 CHECK (revision >= 1), -- any change; stale edits are refused
    expires_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    rotated_at timestamptz,
    last_used_at timestamptz,
    revealed_at timestamptz,
    check_status text CHECK (check_status IN ('ok','rejected','unreachable','unsupported')),
    checked_at timestamptz,
    CHECK (CASE WHEN kind = 'openai-compatible' THEN alias IS NOT NULL AND base_url IS NOT NULL
                ELSE alias IS NULL AND base_url IS NULL END),
    CHECK (kind IN ('openai','anthropic','deepseek','ollama-cloud','openai-compatible','github')
           OR (hint IS NULL AND previous_hint IS NULL)),
    CHECK (kind IN ('openai','anthropic','deepseek','ollama-cloud','openai-compatible') OR models = '{}'),
    CHECK (project_id IS NULL OR models = '{}')
);
CREATE UNIQUE INDEX vault_one_per_kind ON vault_entries
    (coalesce(project_id, '00000000-0000-0000-0000-000000000000'), kind, coalesce(alias, ''))
    WHERE kind NOT IN ('custom', 'cloudflare');
CREATE UNIQUE INDEX vault_names ON vault_entries
    (coalesce(project_id, '00000000-0000-0000-0000-000000000000'), lower(name));
CREATE TABLE vault_events (
    id bigserial PRIMARY KEY,
    entry_id uuid,
    action text NOT NULL CHECK (action IN ('create','rotate','reveal','delete','import','reset','edit','test')),
    remote boolean NOT NULL,
    at timestamptz NOT NULL DEFAULT now()
);
