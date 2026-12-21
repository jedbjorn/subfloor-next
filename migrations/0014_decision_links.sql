-- Keep obsolete proposals for authorship/history. Only a published decision
-- can occupy the single replacement slot for its predecessor.
ALTER TABLE decisions DROP CONSTRAINT decisions_status_check,
    ADD CONSTRAINT decisions_status_check CHECK (status IN ('active','proposed','superseded','obsolete'));
DROP INDEX one_replacement;
CREATE UNIQUE INDEX one_replacement ON decisions(supersedes) WHERE status IN ('active','superseded');
DROP INDEX current_decisions;
CREATE INDEX current_decisions ON decisions(project_id,created_at DESC) WHERE status IN ('active','proposed');

UPDATE decisions d SET status='obsolete'
FROM decisions parent
WHERE d.status='proposed' AND d.project_id=parent.project_id
  AND parent.id=d.supersedes AND parent.status='superseded';

-- Trace each published chain backwards from its active tip. A feature may
-- already link to several versions. Repair its links and bump its revision
-- just once. Unpublished proposals never supplied feature instructions.
WITH RECURSIVE replacements(project_id,previous,active) AS (
    SELECT project_id,supersedes,id FROM decisions
    WHERE status='active' AND supersedes IS NOT NULL
    UNION ALL
    SELECT d.project_id,d.supersedes,r.active FROM replacements r
    JOIN decisions d ON d.id=r.previous AND d.project_id=r.project_id
    WHERE d.status='superseded' AND d.supersedes IS NOT NULL
), removed AS (
    DELETE FROM feature_decisions fd USING features f,decisions d
    WHERE fd.feature_id=f.id AND fd.decision_id=d.id AND f.project_id=d.project_id
      AND d.status<>'active'
    RETURNING f.project_id,fd.feature_id,fd.decision_id
), restored AS (
    INSERT INTO feature_decisions(feature_id,decision_id)
    SELECT m.feature_id,r.active FROM removed m
    JOIN replacements r ON r.project_id=m.project_id AND r.previous=m.decision_id
    ON CONFLICT DO NOTHING
), changed AS (
    UPDATE features SET revision=revision+1,updated_at=now()
    WHERE id IN (SELECT feature_id FROM removed) RETURNING project_id
)
UPDATE projects SET plan_revision=plan_revision+1 WHERE id IN (SELECT project_id FROM changed);
