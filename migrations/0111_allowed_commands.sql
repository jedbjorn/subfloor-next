-- A change of any size can be reviewed, exported and sent to GitHub.
ALTER TABLE delivery_patches DROP CONSTRAINT IF EXISTS delivery_patches_diff_check;
ALTER TABLE delivery_patches ADD CONSTRAINT delivery_patches_diff_check CHECK (diff<>'');

-- Changed in place, so what a neighbouring migration did to it stays.
DO $$
DECLARE
    body text := pg_get_functiondef('git_handoff(runs,uuid,boolean)'::regprocedure);
    whole text := replace(body,'octet_length(r.diff) NOT BETWEEN 1 AND 2097152','coalesce(r.diff,'''')=''''');
BEGIN
    IF whole=body THEN
        RAISE EXCEPTION 'git_handoff no longer has its size limit where this migration expects it';
    END IF;
    EXECUTE whole;
END $$;

-- Agents can change what a card says.
ALTER TABLE run_record_writes DROP CONSTRAINT run_record_writes_action_check,
    ADD CONSTRAINT run_record_writes_action_check CHECK (action IN ('opened','added','resolved','moved',
        'edited','created','saved','revised','published','proposed','noted','asked','same'));

-- Commands a person always allows in a project, exactly as written. They
-- count for that person's own agents only.
CREATE TABLE allowed_commands (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    login text NOT NULL,
    command text NOT NULL CHECK (command<>''),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id,login,command)
);
