-- Keep numbering off the project and source rows. Undo of a pristine v1
-- transfer verifies every original column and xmin across host upgrades.
CREATE TABLE planning_counters (
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    kind text CHECK (kind IN ('streams','documents','flags','decisions')),
    last_number integer NOT NULL CHECK (last_number > 0),
    PRIMARY KEY (project_id,kind)
);
ALTER TABLE documents ADD UNIQUE(project_id,id);
ALTER TABLE flags ADD UNIQUE(project_id,id);
ALTER TABLE decisions ADD UNIQUE(project_id,id);

CREATE TABLE stream_numbers (
    project_id uuid NOT NULL,
    stream_id uuid PRIMARY KEY,
    number integer NOT NULL CHECK (number > 0),
    UNIQUE(project_id,number),
    FOREIGN KEY(project_id,stream_id) REFERENCES streams(project_id,id) ON DELETE CASCADE
);
CREATE TABLE document_numbers (
    project_id uuid NOT NULL,
    document_id uuid PRIMARY KEY,
    number integer NOT NULL CHECK (number > 0),
    original_title text,
    revision_feature jsonb,
    UNIQUE(project_id,number),
    FOREIGN KEY(project_id,document_id) REFERENCES documents(project_id,id) ON DELETE CASCADE
);
CREATE TABLE flag_numbers (
    project_id uuid NOT NULL,
    flag_id uuid PRIMARY KEY,
    number integer NOT NULL CHECK (number > 0),
    original_title text,
    UNIQUE(project_id,number),
    FOREIGN KEY(project_id,flag_id) REFERENCES flags(project_id,id) ON DELETE CASCADE
);
CREATE TABLE decision_numbers (
    project_id uuid NOT NULL,
    decision_id uuid PRIMARY KEY,
    number integer NOT NULL CHECK (number > 0),
    UNIQUE(project_id,number),
    FOREIGN KEY(project_id,decision_id) REFERENCES decisions(project_id,id) ON DELETE CASCADE
);

CREATE FUNCTION feature_reference(project uuid, feature uuid) RETURNS jsonb
LANGUAGE sql STABLE STRICT AS $$
    SELECT jsonb_build_object('id',f.id,'number',n.number,'title',f.title)
    FROM features f JOIN feature_numbers n ON n.project_id=f.project_id AND n.feature_id=f.id
    WHERE f.project_id=project AND f.id=feature
$$;

-- A ruling has no separately authored title. Derive a single-line name
-- without treating Markdown or directional controls as part of its label.
CREATE FUNCTION decision_title(body text) RETURNS text
LANGUAGE sql IMMUTABLE STRICT AS $$
    WITH heading AS (
        SELECT btrim(regexp_replace(split_part(ltrim(translate(body,U&'\000d\0085\2028\2029',repeat(chr(10),4)),E' \t\n'),
            chr(10),1),U&'[[:cntrl:]\061c\200e\200f\202a-\202e\2066-\2069]+',' ','g')) AS line
    ), lead AS (
        SELECT coalesce(nullif(regexp_replace(line,'^#+ +',''),''),'Name unavailable') AS name FROM heading
    )
    SELECT CASE WHEN length(name)>96 THEN rtrim(left(name,95))||'…' ELSE name END FROM lead
$$;

-- Serialize allocations per project and kind. Documents and specs share
-- one counter, including frozen publications and imported checklists.
CREATE FUNCTION assign_planning_number() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE assigned integer;
BEGIN
    INSERT INTO planning_counters VALUES(NEW.project_id,TG_TABLE_NAME,1)
    ON CONFLICT (project_id,kind) DO UPDATE SET last_number=planning_counters.last_number+1
    RETURNING last_number INTO assigned;
    CASE TG_TABLE_NAME
        WHEN 'streams' THEN INSERT INTO stream_numbers VALUES(NEW.project_id,NEW.id,assigned);
        WHEN 'documents' THEN
            INSERT INTO document_numbers VALUES(NEW.project_id,NEW.id,assigned,
                CASE WHEN NEW.revision=1 THEN NEW.title END,feature_reference(NEW.project_id,NEW.feature_id));
        WHEN 'flags' THEN INSERT INTO flag_numbers VALUES(NEW.project_id,NEW.id,assigned,
                CASE WHEN NEW.revision=1 THEN NEW.title END);
        WHEN 'decisions' THEN INSERT INTO decision_numbers VALUES(NEW.project_id,NEW.id,assigned);
    END CASE;
    RETURN NULL;
END $$;
CREATE TRIGGER assign_stream_number AFTER INSERT ON streams
    FOR EACH ROW EXECUTE FUNCTION assign_planning_number();
CREATE TRIGGER assign_document_number AFTER INSERT ON documents
    FOR EACH ROW EXECUTE FUNCTION assign_planning_number();
CREATE TRIGGER assign_flag_number AFTER INSERT ON flags
    FOR EACH ROW EXECUTE FUNCTION assign_planning_number();
CREATE TRIGGER assign_decision_number AFTER INSERT ON decisions
    FOR EACH ROW EXECUTE FUNCTION assign_planning_number();

INSERT INTO stream_numbers
    SELECT project_id,id,row_number() OVER (PARTITION BY project_id ORDER BY id) FROM streams;
INSERT INTO document_numbers
    SELECT d.project_id,d.id,row_number() OVER (PARTITION BY d.project_id ORDER BY d.updated_at,d.id),
        CASE WHEN d.revision=1 THEN d.title ELSE h.title END,NULL
    FROM documents d LEFT JOIN document_revisions h ON h.document_id=d.id AND h.revision=1;
INSERT INTO flag_numbers
    SELECT project_id,id,row_number() OVER (PARTITION BY project_id ORDER BY updated_at,id),
        CASE WHEN revision=1 THEN title END FROM flags;
INSERT INTO decision_numbers
    SELECT project_id,id,row_number() OVER (PARTITION BY project_id ORDER BY created_at,id) FROM decisions;
INSERT INTO planning_counters
    SELECT project_id,'streams',max(number) FROM stream_numbers GROUP BY project_id UNION ALL
    SELECT project_id,'documents',max(number) FROM document_numbers GROUP BY project_id UNION ALL
    SELECT project_id,'flags',max(number) FROM flag_numbers GROUP BY project_id UNION ALL
    SELECT project_id,'decisions',max(number) FROM decision_numbers GROUP BY project_id;

-- Current names cannot substantiate historical titles. Recover only stable
-- identifiers on old reviews. Do not alter the JSON used for split staleness.
ALTER TABLE document_revisions ADD COLUMN feature_ref jsonb;
ALTER TABLE spec_reviews ADD COLUMN number integer, ADD COLUMN feature_ref jsonb;
UPDATE spec_reviews s SET number=n.number
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    JOIN document_numbers n ON n.project_id=c.project_id
    WHERE r.id=s.run_id AND s.document_id=n.document_id;
ALTER TABLE stream_splits ADD COLUMN number integer;
UPDATE stream_splits s SET number=n.number
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    JOIN stream_numbers n ON n.project_id=c.project_id
    WHERE r.id=s.run_id AND s.stream_id=n.stream_id;

-- Preserve mappings after undo without putting bodies or decision text
-- in the ledger. A task points to the generated checklist document.
CREATE TABLE legacy_numbers (
    import_id uuid,
    kind text,
    source_id bigint,
    number integer NOT NULL CHECK (number > 0),
    checklist_title text,
    PRIMARY KEY(import_id,kind,source_id),
    FOREIGN KEY(import_id,kind,source_id) REFERENCES legacy_items ON DELETE CASCADE
);
CREATE VIEW legacy_number_sources AS
    SELECT l.import_id,l.kind,l.source_id,coalesce(s.number,f.number,d.number,t.number,r.number) AS number,
        CASE WHEN l.kind='task' THEN d.original_title END AS checklist_title
    FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id
    LEFT JOIN stream_numbers s ON l.kind='stream' AND s.project_id=i.project_id AND s.stream_id=l.id
    LEFT JOIN feature_numbers f ON l.kind='feature' AND f.project_id=i.project_id AND f.feature_id=l.id
    LEFT JOIN document_numbers d ON l.kind IN ('document','task') AND d.project_id=i.project_id AND d.document_id=l.id
    LEFT JOIN flag_numbers t ON l.kind='flag' AND t.project_id=i.project_id AND t.flag_id=l.id
    LEFT JOIN decision_numbers r ON l.kind='decision' AND r.project_id=i.project_id AND r.decision_id=l.id
    WHERE i.undone_at IS NULL;
INSERT INTO legacy_numbers SELECT * FROM legacy_number_sources WHERE number IS NOT NULL;
