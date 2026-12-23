-- Vault entries belong to a person. Entries from before this are the server
-- owner's ('local') and open as they did. A member keeps provider and search
-- keys for their own runs; everything else in the vault stays the owner's.
ALTER TABLE vault_entries ADD COLUMN owner_login text NOT NULL DEFAULT 'local' REFERENCES operators;
ALTER TABLE vault_entries ADD CONSTRAINT vault_member_kinds CHECK (owner_login='local'
    OR kind IN ('openai','anthropic','deepseek','ollama-cloud','openai-compatible','brave','tavily'));
DROP INDEX vault_one_per_kind;
CREATE UNIQUE INDEX vault_one_per_kind ON vault_entries
    (owner_login, coalesce(project_id, '00000000-0000-0000-0000-000000000000'), kind, coalesce(alias, ''))
    WHERE kind NOT IN ('custom', 'cloudflare');
DROP INDEX vault_names;
CREATE UNIQUE INDEX vault_names ON vault_entries
    (owner_login, coalesce(project_id, '00000000-0000-0000-0000-000000000000'), lower(name));

-- Whose entry a vault finding is about: it is theirs to see and rotate. Null
-- is the server owner's.
ALTER TABLE exposure_findings ADD COLUMN entry_owner text;
