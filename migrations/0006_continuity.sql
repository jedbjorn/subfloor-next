ALTER TABLE operators ADD COLUMN history_kib integer NOT NULL DEFAULT 256 CHECK(history_kib IN (64,128,256,512));
ALTER TABLE runs
    ADD COLUMN session_id uuid,
    ADD COLUMN session_scope text,
    ADD COLUMN native_compacted boolean NOT NULL DEFAULT false;
ALTER TABLE runs ADD COLUMN session_decisions uuid[] NOT NULL DEFAULT '{}';
ALTER TABLE projects ADD COLUMN plan_revision bigint NOT NULL DEFAULT 0;
