-- A one-time clean start. Keep project rules, frozen run evidence, import
-- receipts and the counters (an old reference must never name a new item).
UPDATE projects SET plan_revision=plan_revision+1
WHERE id IN (SELECT project_id FROM decisions);
UPDATE features SET revision=revision+1, updated_at=now()
WHERE id IN (SELECT feature_id FROM feature_decisions);
DELETE FROM feature_decisions;
DELETE FROM run_record_writes WHERE kind='decision';
DELETE FROM decision_submissions;
DELETE FROM decisions;
-- Do not resume a provider session that still remembers a cleared decision.
UPDATE runs SET session_scope=NULL WHERE cardinality(session_decisions)>0;

ALTER TABLE decisions
    ADD COLUMN memory boolean NOT NULL DEFAULT false,
    ADD COLUMN memory_feature uuid REFERENCES features,
    ADD COLUMN impact double precision NOT NULL DEFAULT 0 CHECK (impact BETWEEN 0 AND 1),
    ADD COLUMN feedback_at timestamptz,
    ADD COLUMN positive boolean NOT NULL DEFAULT false,
    ADD COLUMN rejected boolean NOT NULL DEFAULT false,
    ADD COLUMN deferred boolean NOT NULL DEFAULT false,
    ADD COLUMN sources jsonb NOT NULL DEFAULT '[]',
    ADD CONSTRAINT concise_memory CHECK (NOT memory OR char_length(btrim(body)) BETWEEN 1 AND 280),
    ADD CONSTRAINT single_scope CHECK (memory_feature IS NULL OR memory);
CREATE INDEX current_memory ON decisions(project_id,memory_feature,impact)
    WHERE status='active';

-- Personal memory never joins a project, even in a one-member workspace.
CREATE TABLE preferences (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    login text NOT NULL REFERENCES operators ON DELETE CASCADE,
    body text NOT NULL CHECK (char_length(btrim(body)) BETWEEN 1 AND 280),
    impact double precision NOT NULL CHECK (impact BETWEEN 0 AND 1),
    active boolean NOT NULL DEFAULT true,
    feedback_at timestamptz,
    positive boolean NOT NULL DEFAULT false,
    rejected boolean NOT NULL DEFAULT false,
    sources jsonb NOT NULL DEFAULT '[]',
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX personal_memory ON preferences(login,active,impact);

ALTER TABLE run_record_writes DROP CONSTRAINT run_record_writes_kind_check,
    ADD CONSTRAINT run_record_writes_kind_check CHECK (kind IN
        ('flag','feature','document','decision','rule','preference'));
