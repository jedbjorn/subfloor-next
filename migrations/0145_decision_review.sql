-- An admin's new wording can draw on a waiting proposal as well as any
-- number of active originals. The proposal never was in force, so keep its
-- provenance separately from the active decisions in decision_replaces.
CREATE TABLE decision_consolidations (
    decision_id uuid PRIMARY KEY REFERENCES decisions ON DELETE CASCADE,
    proposal_id uuid UNIQUE REFERENCES decisions ON DELETE SET NULL
);

-- Use one test everywhere a proposal is shown or can be accepted. A question
-- on a previous submission is historical once the proposal is closed.
CREATE FUNCTION decision_review(decision uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT nullif(answers->'review','[]'::jsonb) FROM decision_submissions
    WHERE decision_id=decision
$$;

ALTER FUNCTION decision_submission_item(uuid,text) RENAME TO decision_submission_base;
CREATE FUNCTION decision_submission_item(decision uuid, reader text) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT item || CASE WHEN item->>'status'='proposed'
        THEN jsonb_strip_nulls(jsonb_build_object('review',decision_review(decision)))
        ELSE '{}'::jsonb END
    FROM decision_submission_base(decision,reader) item
$$;
