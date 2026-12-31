-- Record what the launch builds, not the list of specs supplied as
-- context. NULL is a pre-upgrade launch; an empty list means no match.
ALTER TABLE runs ADD COLUMN build_specs uuid[];

CREATE FUNCTION launch_specs(project uuid, feature uuid, assignment text, selected integer, reply uuid, sprint boolean)
RETURNS uuid[] LANGUAGE plpgsql STABLE AS $$
DECLARE
    scope text := split_part(assignment,E'\n\nAcceptance criteria\n',1);
    mentions_spec boolean := scope ~* '\mspec\s*#\s*[0-9]';
    named text := selected::text;
    saved uuid[];
BEGIN
    IF named IS NULL AND mentions_spec THEN
        -- An assignment heading, not a mention in instructions, a quoted
        -- reference or a list of specs. Never guess between two numbers.
        named := substring(scope FROM '(?i)^\s*(?:please\s+)?(?:(?:build|implement|deliver)\s+(?:part\s+[0-9]+\s+of\s+)?)?spec\s*#\s*([1-9][0-9]{0,9})\M');
        IF EXISTS (
            SELECT FROM regexp_matches(scope,'\mspec\s*#\s*([0-9]+)','gi') m WHERE m[1]<>named
        ) THEN named := NULL; END IF;
    END IF;
    IF named IS NOT NULL THEN
        RETURN ARRAY(SELECT d.id FROM document_numbers n JOIN documents d ON d.id=n.document_id
                     WHERE n.project_id=project AND n.number=named::bigint AND d.kind='spec'
                       AND (feature IS NULL OR d.feature_id=feature));
    ELSIF sprint AND feature IS NOT NULL THEN
        -- Only an explicit target narrows a feature sprint. Neither prose
        -- references nor the specs saved on the launching turn define it.
        RETURN ARRAY(SELECT id FROM documents WHERE project_id=project AND feature_id=feature
                     AND kind='spec' AND NOT retired AND NOT frozen);
    ELSIF mentions_spec THEN
        RETURN '{}';
    END IF;
    -- Keep a direct link to a single save, not to a proposal whose
    -- scope the person replaced in the form.
    IF reply IS NOT NULL AND NOT EXISTS (
        SELECT FROM launch_proposals WHERE run_id=reply
          AND split_part(proposal->>'request',E'\n\nAcceptance criteria\n',1)<>scope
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

CREATE OR REPLACE FUNCTION clear_built_results(target_run uuid) RETURNS void LANGUAGE sql AS $$
    WITH RECURSIVE finished(id,project,owner) AS (
        SELECT r.id,c.project_id,c.owner_login
        FROM runs r JOIN conversations c ON c.id=r.conversation_id
        WHERE r.kind IN ('build','sprint') AND r.status='verified'
          AND (target_run IS NULL OR r.id=target_run)
        UNION
        SELECT p.id,f.project,f.owner
        FROM finished f JOIN runs r ON r.id=f.id
        JOIN runs p ON p.id=coalesce(r.job_parent,CASE WHEN r.kind='sprint' THEN (r.delivery#>>'{linked,run}')::uuid END)
        JOIN conversations c ON c.id=p.conversation_id AND c.project_id=f.project AND c.owner_login=f.owner
    ), attempts AS (
        SELECT id FROM finished
        UNION ALL
        SELECT p.id FROM finished f JOIN runs r ON r.id=f.id
        JOIN runs p ON (p.conversation_id=r.conversation_id OR p.sprint_run=r.sprint_run)
            AND p.kind=r.kind
            AND p.sprint_item IS NOT DISTINCT FROM r.sprint_item
            AND (p.created_at,p.id)<(r.created_at,r.id)
        WHERE p.status IN ('blocked','failed','cancelled')
        UNION ALL
        SELECT u.id FROM finished f JOIN runs u ON u.sprint_run=f.id
        WHERE u.status IN ('blocked','failed','cancelled')
    ), saves AS MATERIALIZED (
        -- A file can still be unseen after its spec receipt was read.
        SELECT w.id,w.run_id,w.item_id,w.created_at,w.project_id,u.owner_login
        FROM (SELECT DISTINCT run_id,owner_login FROM unseen_results WHERE NOT built AND kind IN ('spec','file')) u
        JOIN run_record_writes w ON w.run_id=u.run_id AND w.kind='document' AND w.action IN ('saved','revised')
        JOIN documents d ON d.id=w.item_id AND d.kind='spec'
    ), specs AS (
        -- Keep the old launch links for work already under way. Units
        -- never finish the sprint's specs.
        SELECT w.id,w.run_id
        FROM finished f JOIN runs r ON r.id=f.id AND r.sprint_run IS NULL
        JOIN saves w ON w.project_id=f.project AND w.owner_login=f.owner AND w.created_at<=r.created_at
        WHERE w.item_id=ANY(r.build_specs) OR (r.build_specs IS NULL AND (
               (r.kind='sprint' AND starts_with(r.feature_context,'Project links (feature then specs) ')
                AND strpos(split_part(r.feature_context,E'\n',1),' ?tab=docs&doc='||w.item_id)>0)
            OR EXISTS (SELECT FROM launch_proposals WHERE launched_run=r.id AND run_id=w.run_id)
            OR EXISTS (SELECT FROM plan_sprints WHERE sprint=r.id AND reply=w.run_id)))
    )
    UPDATE unseen_results SET built=true
    WHERE NOT built AND (
        (kind IN ('work','file') AND run_id IN (SELECT id FROM attempts))
        OR receipt IN (SELECT id FROM specs)
        OR (kind='file' AND run_id IN (SELECT run_id FROM specs)))
$$;
