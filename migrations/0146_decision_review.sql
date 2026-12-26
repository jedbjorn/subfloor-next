-- An admin's new wording can draw on a waiting proposal as well as any
-- number of active originals. The proposal never was in force, so keep its
-- provenance separately from the active decisions in decision_replaces.
CREATE TABLE decision_consolidations (
    decision_id uuid PRIMARY KEY REFERENCES decisions ON DELETE CASCADE,
    proposal_id uuid UNIQUE REFERENCES decisions ON DELETE SET NULL
);

-- A pending exception still needs a decision when the rule it refers to
-- changes. Follow accepted replacements, and follow an undone replacement
-- back to its originals. Preserve the model's actual answers for history.
CREATE FUNCTION current_review(project uuid, links jsonb) RETURNS jsonb LANGUAGE sql STABLE STRICT AS $$
    WITH RECURSIVE related(id,relation) AS (
        SELECT n.decision_id,r.relation FROM jsonb_to_recordset(links) r(number int,relation text)
        JOIN decision_numbers n ON n.project_id=project AND n.number=r.number
        UNION
        SELECT next.id,r.relation FROM related r JOIN decisions d ON d.id=r.id
        CROSS JOIN LATERAL (
            SELECT v.decision_id FROM decision_replaces v JOIN decisions newer ON newer.id=v.decision_id
            WHERE d.status='superseded' AND v.replaces=r.id AND newer.status IN ('active','superseded')
            UNION ALL
            SELECT v.replaces FROM decision_replaces v WHERE d.status='obsolete' AND v.decision_id=r.id
        ) next(id)
    )
    SELECT coalesce(jsonb_agg(jsonb_build_object('number',n.number,'relation',r.relation)
                   ORDER BY n.number,r.relation),links)
    FROM related r JOIN decisions d ON d.id=r.id AND d.status='active'
    JOIN decision_numbers n ON n.project_id=project AND n.decision_id=d.id
$$;

CREATE FUNCTION decision_review(decision uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    -- Timing comes from the current filing, including changes in another
    -- tab. A future policy must not silently retire a policy in force now.
    SELECT nullif(coalesce(current_review(d.project_id,nullif(s.answers->'review','[]'::jsonb)),'[]')
        || CASE WHEN d.later AND d.status='proposed' THEN coalesce((
            SELECT jsonb_agg(jsonb_build_object('number',n.number,'relation','later') ORDER BY n.number)
            FROM decision_replaces r JOIN decisions old ON old.id=r.replaces
            JOIN decision_numbers n ON n.decision_id=old.id
            WHERE r.decision_id=d.id AND NOT old.later
        ),'[]') ELSE '[]' END,'[]')
    FROM decisions d JOIN decision_submissions s ON s.decision_id=d.id WHERE d.id=decision
$$;

ALTER FUNCTION decision_submission_item(uuid,text) RENAME TO decision_submission_base;
CREATE FUNCTION decision_submission_item(decision uuid, reader text) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT item || CASE WHEN item->>'status'='proposed'
        THEN jsonb_strip_nulls(jsonb_build_object('review',decision_review(decision)))
        ELSE '{}'::jsonb END
    FROM decision_submission_base(decision,reader) item
$$;
