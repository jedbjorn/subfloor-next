-- What a piece of work is called beside its number: "Quick fix #12". The
-- series, the numbers and the runs stay as they are. A mini-sprint comes from
-- PLN; a Build from DEV is a quick fix, reviewed or not. Kept at launch like
-- the title, because one reviewed before this and one after look the same.
ALTER TABLE work_labels ADD COLUMN label text;

CREATE FUNCTION work_kind(r runs) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN r.kind='sprint' OR r.sprint_run IS NOT NULL THEN 'Sprint'
        WHEN r.delivery->>'agreed'='true' THEN 'Mini-sprint' ELSE 'Quick fix' END
$$;
-- A reviewed Build from before was a mini-sprint, and keeps that name.
UPDATE work_labels w SET label=CASE WHEN w.unit IS NULL AND r.kind='build' AND r.delivery IS NOT NULL
    THEN 'Mini-sprint' ELSE work_kind(r) END
FROM runs r WHERE r.id=w.run_id AND w.number IS NOT NULL;
ALTER TABLE work_labels ADD CHECK ((number IS NULL) = (label IS NULL));

-- As in 0096, with the name.
CREATE OR REPLACE FUNCTION assign_work_label() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE project uuid; owner text; assigned integer; part integer; name text;
BEGIN
    SELECT project_id,owner_login INTO STRICT project,owner
    FROM conversations WHERE id=NEW.conversation_id;
    IF NEW.sprint_item IS NOT NULL THEN
        SELECT w.unit,work_title(w.title),l.number INTO part,name,assigned FROM work_items w
        JOIN work_labels l ON l.run_id=w.run_id WHERE w.id=NEW.sprint_item;
    ELSIF NEW.kind IN ('build','sprint') THEN
        INSERT INTO work_counters VALUES(project,owner,1)
        ON CONFLICT (project_id,owner_login) DO UPDATE SET last_number=work_counters.last_number+1
        RETURNING last_number INTO assigned;
        name := work_title(NEW.prompt);
    END IF;
    INSERT INTO work_labels(project_id,owner_login,conversation_id,run_id,number,title,feature_ref,unit,label)
    VALUES(project,owner,NEW.conversation_id,NEW.id,assigned,
        CASE WHEN assigned IS NOT NULL THEN name END,
        feature_reference(project,NEW.feature_id),CASE WHEN assigned IS NOT NULL THEN part END,
        CASE WHEN assigned IS NOT NULL THEN work_kind(NEW) END);
    RETURN NULL;
END $$;
CREATE OR REPLACE VIEW work_references AS
    SELECT project_id,owner_login,conversation_id,run_id,feature_ref,
        CASE WHEN number IS NOT NULL THEN jsonb_build_object('id',run_id,'number',number,'title',title,'label',label)
            ||CASE WHEN unit IS NULL THEN '{}'::jsonb ELSE jsonb_build_object('unit',unit) END END AS work_ref
    FROM work_labels;

-- The same name in one line, for an agent: "Sprint #12 unit 2 · Import rates".
CREATE FUNCTION work_line(w work_labels) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT w.label||' #'||w.number||coalesce(' unit '||w.unit,'')||' · '||w.title
$$;
