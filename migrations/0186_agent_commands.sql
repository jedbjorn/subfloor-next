-- What an agent decides comes as a command, never out of its text.

-- How to tell that the work is done, as its launch gave it.
ALTER TABLE runs ADD COLUMN criteria text;

-- The turn that closes a chat out marks where the work stands (src/marks.rs):
-- a note, and the records it is about as [kind, number].
ALTER TABLE chat_closings ADD COLUMN marks jsonb;
ALTER TABLE current_states ADD COLUMN records jsonb NOT NULL DEFAULT '[]';

-- The specs a launch builds: the one it names, a sprint's feature with its
-- open specs, or the one spec saved in the turn that proposed it. The text of
-- the assignment says nothing about it (0174 searched it for a number).
CREATE OR REPLACE FUNCTION launch_specs(project uuid, feature uuid, assignment text, selected integer, reply uuid, sprint boolean)
RETURNS uuid[] LANGUAGE plpgsql STABLE AS $$
DECLARE
    saved uuid[];
BEGIN
    IF selected IS NOT NULL THEN
        RETURN ARRAY(SELECT d.id FROM document_numbers n JOIN documents d ON d.id=n.document_id
                     WHERE n.project_id=project AND n.number=selected AND d.kind='spec'
                       AND (feature IS NULL OR d.feature_id=feature));
    ELSIF sprint AND feature IS NOT NULL THEN
        RETURN ARRAY(SELECT id FROM documents WHERE project_id=project AND feature_id=feature
                     AND kind='spec' AND NOT retired AND NOT frozen);
    END IF;
    -- Not when the person changed the proposed assignment in the form.
    IF reply IS NOT NULL AND NOT EXISTS (
        SELECT FROM launch_proposals WHERE run_id=reply
          AND btrim(proposal->>'request',E' \n\t')<>btrim(assignment,E' \n\t')
    ) THEN
        SELECT array_agg(DISTINCT d.id) INTO saved
        FROM run_record_writes w JOIN documents d ON d.id=w.item_id
        WHERE w.run_id=reply AND w.project_id=project AND w.kind='document'
          AND w.action IN ('saved','revised') AND d.kind='spec'
          AND (feature IS NULL OR d.feature_id=feature);
        IF cardinality(saved)=1 THEN RETURN saved; END IF;
    END IF;
    RETURN '{}';
END $$;
