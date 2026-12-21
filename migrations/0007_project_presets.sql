-- A saved choice follows one operator in one project. Copy the old per-login
-- settings once, with no ongoing inheritance into newly created projects.
CREATE TABLE project_model_presets (
    project_id uuid NOT NULL,
    LIKE model_presets INCLUDING DEFAULTS INCLUDING CONSTRAINTS,
    PRIMARY KEY (project_id, login, role, workload),
    FOREIGN KEY (project_id, login) REFERENCES members ON DELETE CASCADE
);
INSERT INTO project_model_presets(project_id, login, role, workload, provider, model, effort)
SELECT m.project_id, p.login, p.role, p.workload, p.provider, p.model, p.effort
FROM model_presets p JOIN members m USING (login)
WHERE p.provider <> 'codex' OR p.model IS NOT NULL OR p.effort IS NOT NULL;
DROP TABLE model_presets;
ALTER TABLE project_model_presets RENAME TO model_presets;
