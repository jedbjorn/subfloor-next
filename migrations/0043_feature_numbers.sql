-- Leave feature and project rows untouched. Legacy import undo compares
-- their complete contents and xmin, including across host upgrades.
CREATE TABLE feature_numbers (
    project_id uuid NOT NULL,
    feature_id uuid PRIMARY KEY,
    number integer NOT NULL CHECK (number > 0),
    UNIQUE (project_id,number),
    FOREIGN KEY (project_id,feature_id) REFERENCES features(project_id,id) ON DELETE CASCADE
);
CREATE TABLE feature_counters (
    project_id uuid PRIMARY KEY REFERENCES projects ON DELETE CASCADE,
    last_number integer NOT NULL CHECK (last_number > 0)
);

-- A project's counter survives removal of any card, including import undo.
-- Serialize allocations even for inserts outside the roadmap editor.
CREATE FUNCTION assign_feature_number() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE assigned integer;
BEGIN
    INSERT INTO feature_counters(project_id,last_number) VALUES(NEW.project_id,1)
    ON CONFLICT (project_id) DO UPDATE SET last_number=feature_counters.last_number+1
    RETURNING last_number INTO assigned;
    INSERT INTO feature_numbers(project_id,feature_id,number) VALUES(NEW.project_id,NEW.id,assigned);
    RETURN NULL;
END $$;
CREATE TRIGGER assign_feature_number AFTER INSERT ON features
    FOR EACH ROW EXECUTE FUNCTION assign_feature_number();

INSERT INTO feature_numbers(project_id,feature_id,number)
    SELECT project_id,id,row_number() OVER (PARTITION BY project_id ORDER BY updated_at,id)
    FROM features;
INSERT INTO feature_counters(project_id,last_number)
    SELECT project_id,max(number) FROM feature_numbers GROUP BY project_id;

-- The command supplies scope from shared records. It never authorizes
-- a manual skill invocation embedded in those records.
ALTER TABLE run_requests ADD COLUMN sprint_go boolean NOT NULL DEFAULT false;
