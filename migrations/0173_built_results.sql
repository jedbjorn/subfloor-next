-- A verified delivery is already built. Keep 'complete' (unverified)
-- results, and don't recreate a notice if an output arrives after the check.
CREATE FUNCTION skip_built_result() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT FROM runs WHERE id=NEW.run_id AND kind IN ('build','sprint')
               AND status='verified') THEN RETURN NULL; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER already_built BEFORE INSERT ON unseen_results FOR EACH ROW
    WHEN (NEW.kind IN ('work','file')) EXECUTE FUNCTION skip_built_result();

-- NULL runs the same rule once for the upgrade. Follow only recorded
-- continuations, never a similar title or another chat on the same feature.
CREATE FUNCTION clear_built_results(built uuid) RETURNS void LANGUAGE sql AS $$
    WITH RECURSIVE finished(id,project,owner) AS (
        SELECT r.id,c.project_id,c.owner_login
        FROM runs r JOIN conversations c ON c.id=r.conversation_id
        WHERE r.kind IN ('build','sprint') AND r.status='verified'
          AND (built IS NULL OR r.id=built)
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
        FROM (SELECT DISTINCT run_id,owner_login FROM unseen_results WHERE kind IN ('spec','file')) u
        JOIN run_record_writes w ON w.run_id=u.run_id AND w.kind='document' AND w.action IN ('saved','revised')
        JOIN documents d ON d.id=w.item_id AND d.kind='spec'
    ), specs AS (
        -- The host's first line lists the exact documents in the launch
        -- snapshot. Units inherit it but cannot finish their sprint's spec.
        -- A plan or proposal can also launch directly from the saving turn.
        SELECT w.id,w.run_id
        FROM finished f JOIN runs r ON r.id=f.id AND r.sprint_run IS NULL
        JOIN saves w ON w.project_id=f.project AND w.owner_login=f.owner AND w.created_at<=r.created_at
        WHERE (starts_with(r.feature_context,'Project links (feature then specs) ')
               AND strpos(split_part(r.feature_context,E'\n',1),' ?tab=docs&doc='||w.item_id)>0)
           OR EXISTS (SELECT FROM launch_proposals WHERE launched_run=r.id AND run_id=w.run_id)
           OR EXISTS (SELECT FROM plan_sprints WHERE sprint=r.id AND reply=w.run_id)
    )
    DELETE FROM unseen_results
    WHERE (kind IN ('work','file') AND run_id IN (SELECT id FROM attempts))
       OR receipt IN (SELECT id FROM specs)
       OR (kind='file' AND run_id IN (SELECT run_id FROM specs))
$$;

CREATE FUNCTION verified_results() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM clear_built_results(NEW.id);
    RETURN NULL;
END $$;
CREATE TRIGGER verified_results AFTER INSERT OR UPDATE OF status ON runs FOR EACH ROW
    WHEN (NEW.kind IN ('build','sprint') AND NEW.status='verified')
    EXECUTE FUNCTION verified_results();

SELECT clear_built_results(NULL);
