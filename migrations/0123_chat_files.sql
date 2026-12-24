-- Files a person adds to a chat (src/files.rs). The bytes are in the server's
-- private state, one file per row; the name stays when they are deleted.
CREATE TABLE chat_files (
    id uuid PRIMARY KEY,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    owner_login text NOT NULL REFERENCES operators ON DELETE CASCADE,
    -- Null until the message it was added to is sent.
    conversation_id uuid REFERENCES conversations ON DELETE CASCADE,
    run_id uuid REFERENCES runs ON DELETE CASCADE,
    -- Added to an update of a running turn instead of a new one.
    input_id uuid,
    position integer NOT NULL DEFAULT 0,
    name text NOT NULL,
    -- Its name in the folder the agent sees, one per chat.
    place text,
    bytes bigint NOT NULL,
    kind text NOT NULL CHECK (kind IN ('picture','text','pdf','raw')),
    mime text NOT NULL,
    -- The browser made a smaller or converted copy for the model.
    view boolean NOT NULL DEFAULT false,
    -- What happened with a picture for a model that cannot see.
    sight text,
    created_at timestamptz NOT NULL DEFAULT now(),
    deleted_at timestamptz,
    FOREIGN KEY (run_id,input_id) REFERENCES run_inputs(run_id,id) ON DELETE CASCADE
);
CREATE INDEX chat_files_chat ON chat_files(conversation_id,created_at);
CREATE INDEX chat_files_run ON chat_files(run_id,position);
CREATE INDEX chat_files_unsent ON chat_files(created_at) WHERE conversation_id IS NULL AND deleted_at IS NULL;
CREATE INDEX chat_files_owner ON chat_files(owner_login);
CREATE INDEX chat_files_project ON chat_files(project_id);

-- The person sent only files or a quick start: the prompt is the host's.
ALTER TABLE runs ADD COLUMN unspoken boolean NOT NULL DEFAULT false;
ALTER TABLE run_inputs ADD COLUMN unspoken boolean NOT NULL DEFAULT false;

-- The files of one message as its chat shows them, or nothing.
CREATE FUNCTION chat_file_items(run uuid, input uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_agg(jsonb_strip_nulls(jsonb_build_object('id',id,'name',name,'bytes',bytes,'kind',kind,
        'deleted',CASE WHEN deleted_at IS NOT NULL THEN true END,'sight',sight)) ORDER BY position)
    FROM chat_files WHERE run_id=run AND input_id IS NOT DISTINCT FROM input
$$;
