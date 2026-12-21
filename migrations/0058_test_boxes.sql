-- Test boxes: machines agents install onto and test on. A test box is a
-- property of an existing tailnet machine, decided once by the owner. The
-- host holds every lease. An agent never holds a token it could lose.
CREATE TABLE test_boxes (
    machine_id uuid PRIMARY KEY REFERENCES dev_machines ON DELETE CASCADE,
    -- Decided at onboarding. 'snapshots' arrives with the hypervisor provider;
    -- its hypervisor and domain become extra columns on this row.
    reset text NOT NULL CHECK (reset IN ('snapshots','rolling')),
    -- The box account the host logs in as over Tailscale SSH.
    account text NOT NULL DEFAULT 'sf-test' CHECK (account ~ '^[a-z_][a-z0-9_-]{0,31}$'),
    state text NOT NULL DEFAULT 'idle' CHECK (state IN ('idle','needs_look')),
    -- Why the box needs a look: {reason, residue[], credentials[], note, at}.
    look jsonb CHECK ((state='needs_look') = (look IS NOT NULL)),
    -- The fingerprint after the last clean release or the owner's Accept.
    reference jsonb,
    -- The last cleanup outcome: {result, at}.
    cleanup jsonb,
    -- Discovered facts (os-release, package manager), never typed.
    os jsonb,
    checked_at timestamptz,
    revision bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- One lease of record per box. 'run' leases end with their run.
CREATE TABLE box_leases (
    machine_id uuid PRIMARY KEY REFERENCES test_boxes ON DELETE CASCADE,
    id uuid NOT NULL UNIQUE DEFAULT gen_random_uuid(),
    holder_kind text NOT NULL CHECK (holder_kind IN ('run','upkeep','operator')),
    run_id uuid UNIQUE REFERENCES runs ON DELETE SET NULL,
    project_id uuid REFERENCES projects ON DELETE SET NULL,
    login text,
    role text,
    -- The requested image: NULL on a rolling box; fresh or ready later.
    image text,
    why text NOT NULL DEFAULT '' CHECK (char_length(why) <= 80),
    -- preparing: the host checks the box; held: the agent works;
    -- cleanup: changes went back to the agent once; releasing: the host checks.
    phase text NOT NULL CHECK (phase IN ('preparing','held','cleanup','releasing')),
    taken_at timestamptz NOT NULL DEFAULT now(),
    until timestamptz NOT NULL,
    heartbeat_until timestamptz NOT NULL,
    request_key uuid,
    before jsonb,
    residue jsonb,
    note text CHECK (char_length(note) <= 300),
    uncertain boolean NOT NULL DEFAULT false,
    ending text CHECK (ending IN ('released','run_ended','heartbeat','expired','owner'))
);

-- Waiters, first in first out within a lane. Lane 0 is the owner's,
-- 1 is system upkeep, 2 is every other run.
CREATE TABLE box_queue (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    machine_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE,
    lane smallint NOT NULL CHECK (lane BETWEEN 0 AND 2),
    holder_kind text NOT NULL CHECK (holder_kind IN ('run','upkeep','operator')),
    run_id uuid UNIQUE REFERENCES runs ON DELETE CASCADE,
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    login text,
    role text,
    image text,
    why text NOT NULL DEFAULT '' CHECK (char_length(why) <= 80),
    minutes integer NOT NULL CHECK (minutes BETWEEN 5 AND 240),
    request_key uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    seen_until timestamptz NOT NULL
);
CREATE INDEX box_queue_order ON box_queue (machine_id, lane, created_at, id);

-- What happened to each box. Fixed facts only; never command output.
CREATE TABLE box_events (
    id bigserial PRIMARY KEY,
    machine_id uuid NOT NULL REFERENCES test_boxes ON DELETE CASCADE,
    at timestamptz NOT NULL DEFAULT now(),
    kind text NOT NULL,
    lease_id uuid,
    run_id uuid,
    request_key uuid,
    project_id uuid,
    login text,
    detail jsonb NOT NULL DEFAULT '{}'
);
CREATE INDEX box_events_recent ON box_events (machine_id, at DESC);
CREATE INDEX box_events_request ON box_events (request_key) WHERE request_key IS NOT NULL;

-- Box use counts as machine work: Server counts, inventory and forget
-- protection include it without a parallel system.
CREATE OR REPLACE VIEW machine_work AS
    SELECT r.machine_id,c.project_id,r.status
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status IN ('queued','running') AND r.kind IN ('build','sprint')
    UNION ALL SELECT machine_id,project_id,'follow_up' FROM eligible_job_follow_ups
    UNION ALL SELECT machine_id,project_id,status FROM acceptance_checks WHERE status IN ('queued','running')
    UNION ALL SELECT machine_id,setup_project,'running' FROM machine_maintenance WHERE setup_until>statement_timestamp()
    UNION ALL SELECT machine_id,project_id,'running' FROM box_leases
    UNION ALL SELECT machine_id,project_id,'queued' FROM box_queue;
