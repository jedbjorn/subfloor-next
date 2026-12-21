CREATE TABLE operators (
    login text PRIMARY KEY,
    profile text NOT NULL DEFAULT 'Default',
    style text NOT NULL DEFAULT 'Dark'
);
CREATE TABLE projects (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    path text NOT NULL UNIQUE,
    name text NOT NULL,
    mode text NOT NULL CHECK (mode IN ('solo','team')),
    dev text NOT NULL,
    verify text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE members (
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    login text REFERENCES operators,
    role text NOT NULL CHECK (role IN ('admin','user')),
    PRIMARY KEY (project_id, login)
);
CREATE TABLE conversations (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects,
    owner_login text NOT NULL REFERENCES operators,
    role text NOT NULL CHECK (role IN ('DEV','ADM','PLN','REV')),
    title text NOT NULL,
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX recent_conversations ON conversations (project_id,owner_login,updated_at DESC);
CREATE TABLE runs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    conversation_id uuid NOT NULL REFERENCES conversations,
    kind text NOT NULL CHECK (kind IN ('ask','build','sprint')),
    prompt text NOT NULL,
    status text NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued','running','cancelled','failed','complete','verified','blocked')),
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    progress text NOT NULL DEFAULT 'Queued',
    answer text NOT NULL DEFAULT '',
    diff text NOT NULL DEFAULT '',
    verification text NOT NULL DEFAULT '',
    worktree text NOT NULL DEFAULT '',
    dev text NOT NULL,
    verify text NOT NULL,
    cancel_requested boolean NOT NULL DEFAULT false
);
CREATE INDEX recent_turns ON runs (conversation_id,created_at DESC);
CREATE UNIQUE INDEX one_active_turn ON runs (conversation_id) WHERE status IN ('queued','running');
CREATE INDEX pending ON runs (created_at) WHERE status='queued';
CREATE TABLE decisions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects,
    author text NOT NULL REFERENCES operators,
    accepted_by text REFERENCES operators,
    body text NOT NULL,
    status text NOT NULL CHECK (status IN ('active','proposed','superseded')),
    supersedes uuid REFERENCES decisions,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX one_replacement ON decisions(supersedes) WHERE status <> 'proposed';
CREATE INDEX current_decisions ON decisions(project_id,created_at DESC) WHERE status <> 'superseded';
CREATE TABLE outputs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    run_id uuid NOT NULL REFERENCES runs,
    name text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('video','image','markdown','deck')),
    mime text NOT NULL,
    bytes bytea,
    expires_at timestamptz NOT NULL,
    UNIQUE (run_id,name)
);
CREATE INDEX reclaim ON outputs(expires_at) WHERE bytes IS NOT NULL;
