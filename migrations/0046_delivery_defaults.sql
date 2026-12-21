-- Delivery preferences are private to the same membership as model presets.
-- Removing a member forgets their choices without changing prior receipts.
CREATE TABLE delivery_defaults (
    project_id uuid NOT NULL,
    login text NOT NULL,
    policies jsonb NOT NULL,
    PRIMARY KEY (project_id, login),
    FOREIGN KEY (project_id, login) REFERENCES members ON DELETE CASCADE
);
