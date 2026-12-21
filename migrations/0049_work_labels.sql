-- Builds and sprints share a private sequence. Do not tie it to the current
-- grant: an invitation change must neither reuse numbers nor grant access.
CREATE TABLE work_counters (
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    owner_login text REFERENCES operators,
    last_number integer NOT NULL CHECK (last_number > 0),
    PRIMARY KEY (project_id,owner_login)
);
CREATE TABLE work_labels (
    project_id uuid NOT NULL REFERENCES projects,
    owner_login text NOT NULL REFERENCES operators,
    conversation_id uuid NOT NULL REFERENCES conversations,
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    number integer CHECK (number > 0),
    title text,
    feature_ref jsonb,
    CHECK ((number IS NULL) = (title IS NULL)),
    UNIQUE (project_id,owner_login,number)
);

-- This name belongs to the individual request, never the first chat turn.
-- Ignore leading skill selectors on lines of their own. Keep the prompt intact.
CREATE FUNCTION work_title(prompt text) RETURNS text LANGUAGE sql IMMUTABLE STRICT AS $$
    WITH cleaned AS (
        SELECT ltrim(regexp_replace(replace(prompt,chr(13),chr(10)),
            U&'[\2028\2029]',chr(10),'g'),E' \n\t') AS body
    ), first_line AS (
        SELECT split_part(regexp_replace(body,E'^(\\$[a-z][a-z0-9-]*[ \t]*\n[ \n\t]*)+',''),chr(10),1) AS line
        FROM cleaned
    ), lead AS (
        SELECT coalesce(nullif(btrim(regexp_replace(line,
            U&'[[:cntrl:]\061c\200e\200f\202a-\202e\2066-\2069]+',' ','g')),''),'Name unavailable') AS name
        FROM first_line
    )
    SELECT CASE WHEN length(name)>96 THEN rtrim(left(name,95))||'…' ELSE name END FROM lead
$$;

-- Backfill only what the original assignment establishes. Today's feature
-- title cannot stand in for its title at launch. Never rewrite run evidence.
INSERT INTO work_labels(project_id,owner_login,conversation_id,run_id,number,title)
    SELECT c.project_id,c.owner_login,c.id,r.id,
           row_number() OVER (PARTITION BY c.project_id,c.owner_login ORDER BY r.created_at,r.id),
           work_title(coalesce('Dependabot alert #'||(a.facts->>'number')||' · '||
               (a.facts->>'package')||' ('||(a.facts->>'ecosystem')||')',r.prompt))
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    LEFT JOIN maintenance_attempts a ON a.run_id=r.id AND a.project_id=c.project_id AND c.owner_login='local'
    WHERE r.kind IN ('build','sprint') AND r.job_parent IS NULL AND c.project_id IS NOT NULL;
INSERT INTO work_counters
    SELECT project_id,owner_login,max(number) FROM work_labels GROUP BY project_id,owner_login;

CREATE FUNCTION assign_work_label() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE project uuid; owner text; assigned integer;
BEGIN
    SELECT project_id,owner_login INTO STRICT project,owner
    FROM conversations WHERE id=NEW.conversation_id;
    IF NEW.kind IN ('build','sprint') THEN
        INSERT INTO work_counters VALUES(project,owner,1)
        ON CONFLICT (project_id,owner_login) DO UPDATE SET last_number=work_counters.last_number+1
        RETURNING last_number INTO assigned;
    END IF;
    INSERT INTO work_labels VALUES(project,owner,NEW.conversation_id,NEW.id,assigned,
        CASE WHEN assigned IS NOT NULL THEN work_title(NEW.prompt) END,
        feature_reference(project,NEW.feature_id));
    RETURN NULL;
END $$;
CREATE TRIGGER assign_work_label AFTER INSERT ON runs FOR EACH ROW
    WHEN (NEW.job_parent IS NULL AND (NEW.kind IN ('build','sprint') OR NEW.feature_id IS NOT NULL))
    EXECUTE FUNCTION assign_work_label();

-- Resolve a wake through its original run in the same private conversation.
CREATE VIEW work_references AS
    SELECT project_id,owner_login,conversation_id,run_id,feature_ref,
        CASE WHEN number IS NOT NULL THEN jsonb_build_object('id',run_id,'number',number,'title',title) END AS work_ref
    FROM work_labels;

-- Only an exact, confirmed alert can supply an event's package name. A later
-- sync can change the tracked item. Old attempts kept their own typed facts.
CREATE TABLE maintenance_event_labels (
    event_id uuid PRIMARY KEY REFERENCES maintenance_events ON DELETE CASCADE,
    package text NOT NULL,
    ecosystem text NOT NULL
);
INSERT INTO maintenance_event_labels
    SELECT e.id,a.facts->>'package',a.facts->>'ecosystem'
    FROM maintenance_events e JOIN maintenance_attempts a ON a.run_id=e.run_id AND a.project_id=e.project_id
    WHERE e.source='alert' AND a.facts->>'number'=e.number::text
      AND a.facts->>'package' IS NOT NULL AND a.facts->>'ecosystem' IS NOT NULL;
