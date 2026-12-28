-- Private evidence of what Jev suggested and what REV did with it.
CREATE TABLE review_advice (
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    round integer NOT NULL,
    tree text NOT NULL,
    model text NOT NULL,
    findings jsonb NOT NULL,
    additions jsonb NOT NULL,
    PRIMARY KEY (project_id,run_id,round,tree)
);
CREATE INDEX review_advice_run ON review_advice(run_id);
