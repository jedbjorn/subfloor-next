-- Every command an agent ran on another machine through the host
-- (src/environments/broker.rs). The command is scrubbed of vault values and
-- its output is never kept. Names stay readable after a machine is gone.
CREATE TABLE machine_commands (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    machine_id uuid REFERENCES dev_machines ON DELETE SET NULL,
    machine text NOT NULL,
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    run_id uuid REFERENCES runs ON DELETE SET NULL,
    login text NOT NULL,
    role text NOT NULL,
    command text NOT NULL,
    -- refused: the host did not connect. unanswered: the machine did not.
    -- lost: the connection or the host ended first, so its effect is unknown.
    state text NOT NULL DEFAULT 'running'
        CHECK (state IN ('running','exited','stopped','lost','refused','unanswered')),
    exit_code integer CHECK (exit_code IS NULL OR state = 'exited'),
    started_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    CHECK ((state = 'running') = (finished_at IS NULL))
);
CREATE INDEX machine_commands_machine ON machine_commands (machine_id, id);
CREATE INDEX machine_commands_run ON machine_commands (run_id);
CREATE INDEX machine_commands_running ON machine_commands (id) WHERE state = 'running';
