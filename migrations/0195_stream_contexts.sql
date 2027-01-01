-- Which streams' context an agent has read (src/records/context.rs). The key
-- is the rule: one thread reads the context of one stream once. A chat is one
-- thread, through all its sessions. A step of reviewed work that does not go
-- on in the chat's session is a thread of its own, and so is a subagent.
CREATE TABLE stream_contexts (
    -- The chat, the step whose session it began in, or the subagent's launch.
    thread uuid NOT NULL,
    stream_id uuid NOT NULL REFERENCES streams ON DELETE CASCADE,
    conversation_id uuid NOT NULL REFERENCES conversations ON DELETE CASCADE,
    -- The turn or step that read it.
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    -- The start of the harness it was read in. A step that starts over in a
    -- new session has lost it and may read again.
    launch uuid NOT NULL,
    read_at timestamptz NOT NULL DEFAULT now(),
    -- What the lists held, as a session's other parts: identifiers and codes.
    part jsonb NOT NULL,
    PRIMARY KEY (thread,stream_id)
);
-- For what is deleted with its chat, its run or its stream.
CREATE INDEX stream_contexts_chat ON stream_contexts(conversation_id);
CREATE INDEX stream_contexts_run ON stream_contexts(run_id);
CREATE INDEX stream_contexts_stream ON stream_contexts(stream_id);
