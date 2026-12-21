ALTER TABLE operators ADD COLUMN theme text NOT NULL DEFAULT 'Dark' CHECK (theme IN ('Dark','Light','System'));
CREATE TABLE streams (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects,
    name text NOT NULL,
    purpose text NOT NULL DEFAULT '',
    parent_id uuid,
    UNIQUE (project_id,id),
    FOREIGN KEY (project_id,parent_id) REFERENCES streams(project_id,id)
);
CREATE UNIQUE INDEX unique_stream ON streams(project_id,lower(name));
CREATE TABLE features (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects,
    stream_id uuid,
    title text NOT NULL,
    summary text NOT NULL DEFAULT '',
    criteria text NOT NULL DEFAULT '',
    status text NOT NULL CHECK(status IN ('brainstorm','long_term','near_term','next','in_progress','shipped','retired')),
    revision int NOT NULL DEFAULT 1,
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id,id),
    FOREIGN KEY (project_id,stream_id) REFERENCES streams(project_id,id)
);
CREATE INDEX stream_cards ON features(project_id,stream_id);
CREATE TABLE feature_blockers (
    feature_id uuid REFERENCES features,
    blocker_id uuid REFERENCES features,
    PRIMARY KEY (feature_id,blocker_id),
    CHECK (feature_id <> blocker_id)
);
CREATE TABLE feature_decisions (
    feature_id uuid REFERENCES features,
    decision_id uuid REFERENCES decisions,
    PRIMARY KEY (feature_id,decision_id)
);
CREATE TABLE documents (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects,
    feature_id uuid,
    title text NOT NULL,
    body text NOT NULL,
    kind text NOT NULL CHECK(kind IN ('spec','doc')),
    revision int NOT NULL DEFAULT 1,
    updated_at timestamptz NOT NULL DEFAULT now(),
    retired boolean NOT NULL DEFAULT false,
    FOREIGN KEY (project_id,feature_id) REFERENCES features(project_id,id)
);
CREATE INDEX feature_documents ON documents(project_id,feature_id);
CREATE TABLE flags (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects,
    feature_id uuid,
    title text NOT NULL,
    body text NOT NULL,
    resolved boolean NOT NULL DEFAULT false,
    revision int NOT NULL DEFAULT 1,
    updated_at timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (project_id,feature_id) REFERENCES features(project_id,id)
);
CREATE INDEX feature_flags ON flags(project_id,feature_id);
ALTER TABLE runs ADD COLUMN feature_id uuid REFERENCES features;
ALTER TABLE runs ADD COLUMN feature_context text;
CREATE INDEX feature_runs ON runs(feature_id,created_at DESC) WHERE feature_id IS NOT NULL;
