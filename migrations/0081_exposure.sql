-- Secrets seen in an agent's context. Never the value: a 12-hex fingerprint
-- (sha256 over an install salt kept outside the database, and the value),
-- the rule or vault entry that matched, and where it appeared.
-- project_id NULL holds server-wide findings: DevOps chats and server text
-- that belongs to no project. Only the owner sees those.
CREATE TABLE exposure_findings (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    fingerprint text NOT NULL CHECK (fingerprint ~ '^[0-9a-f]{12}$'),
    rule text CHECK (length(rule) <= 80),         -- a token shape
    entry_id uuid,                                -- a vault entry; kept after the entry is deleted
    entry_name text CHECK (length(entry_name) <= 80),
    first_seen timestamptz NOT NULL DEFAULT now(),
    last_seen timestamptz NOT NULL DEFAULT now(),
    count integer NOT NULL DEFAULT 1 CHECK (count >= 1),
    -- The last ten places, newest first: at, surface, detail (cleaned),
    -- direction, chat, run, owner (the chat owner's login).
    sightings jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(sightings) = 'array'),
    -- Chat owners it was seen for: a member sees findings from their own chats.
    seen_by text[] NOT NULL DEFAULT '{}',
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open','handled')),
    handled_by text,                              -- a login, or 'rotation'
    handled_at timestamptz,
    CHECK ((rule IS NULL) <> (entry_id IS NULL)),
    CHECK ((status = 'handled') = (handled_by IS NOT NULL AND handled_at IS NOT NULL))
);
CREATE UNIQUE INDEX exposure_one_per_secret ON exposure_findings
    (coalesce(project_id, '00000000-0000-0000-0000-000000000000'), fingerprint);
CREATE INDEX exposure_open ON exposure_findings (project_id) WHERE status = 'open';
CREATE INDEX exposure_entries ON exposure_findings (entry_id) WHERE entry_id IS NOT NULL AND status = 'open';
CREATE INDEX vault_events_entry ON vault_events (entry_id, at) WHERE action = 'rotate';

-- Turns whose text was not all scanned because the scanner was busy.
CREATE TABLE exposure_gaps (
    id bigserial PRIMARY KEY,
    run_id uuid,
    conversation_id uuid,
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    skipped integer NOT NULL CHECK (skipped >= 1),
    at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX exposure_gaps_run ON exposure_gaps (run_id) WHERE run_id IS NOT NULL;
