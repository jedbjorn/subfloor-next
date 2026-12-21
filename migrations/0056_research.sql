-- Research search clients and the server-wide web switch. Brave and Tavily
-- keys are integrated (write-only, last-4 hint) and global only; the
-- existing vault_one_per_kind index already allows one per scope.
-- Constraint names are the ones PostgreSQL generated for 0055.
ALTER TABLE vault_entries DROP CONSTRAINT vault_entries_kind_check,
    ADD CONSTRAINT vault_entries_kind_check CHECK (kind IN ('openai','anthropic','deepseek',
        'ollama-cloud','openai-compatible','github','cloudflare','custom','brave','tavily'));
ALTER TABLE vault_entries DROP CONSTRAINT vault_entries_check1,
    ADD CONSTRAINT vault_entries_check1 CHECK (kind IN ('openai','anthropic','deepseek',
        'ollama-cloud','openai-compatible','github','brave','tavily')
        OR (hint IS NULL AND previous_hint IS NULL));
ALTER TABLE vault_entries ADD CONSTRAINT vault_entries_search_global
    CHECK (kind NOT IN ('brave','tavily') OR project_id IS NULL);

-- Native: each harness uses its own web tools in research runs. A client:
-- research uses only that provider, with its global vault key.
CREATE TABLE research_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    revision bigint NOT NULL DEFAULT 0,
    backend text NOT NULL DEFAULT 'native' CHECK (backend IN ('native','ollama','brave','tavily')),
    updated_at timestamptz NOT NULL DEFAULT now()
);
INSERT INTO research_settings DEFAULT VALUES;
