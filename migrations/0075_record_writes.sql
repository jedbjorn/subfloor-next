-- What an agent wrote to its project's records through the records tool,
-- one row per write, shown on the turn. The records keep their own history
-- (document revisions, flag and feature revisions, decision status); this is
-- the turn's receipt, labelled as the record read when it was written.
CREATE TABLE run_record_writes (
    id bigserial PRIMARY KEY,
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('DEV','ADM','PLN','REV')),
    kind text NOT NULL CHECK (kind IN ('flag','feature','document','decision')),
    item_id uuid NOT NULL,
    action text NOT NULL CHECK (action IN ('opened','added','resolved','moved','created',
        'saved','revised','published','proposed')),
    number integer,
    title text NOT NULL,
    detail text NOT NULL DEFAULT '' CHECK (char_length(detail) <= 240),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX run_record_writes_run ON run_record_writes(run_id,id);
