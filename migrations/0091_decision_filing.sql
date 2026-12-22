-- What a submission files (src/decisions.rs): the features it governs, every
-- decision it replaces, and whether it is for later.

ALTER TABLE decisions
    -- Put off, or intended for a later version: known, and not to be built yet.
    ADD COLUMN later boolean NOT NULL DEFAULT false,
    -- When a person last switched that on an active one. A session that read
    -- the decision before then does not resume.
    ADD COLUMN later_changed timestamptz;

-- `decisions.supersedes` names the decision it replaces. When there are more,
-- the others are here, so `supersedes` is set whenever this has rows.
CREATE TABLE decision_retires (
    decision_id uuid REFERENCES decisions ON DELETE CASCADE,
    retires uuid REFERENCES decisions ON DELETE CASCADE,
    PRIMARY KEY (decision_id,retires),
    CHECK (decision_id <> retires)
);
CREATE INDEX decision_retired_by ON decision_retires(retires);

-- All of them. One that another decision replaced meanwhile no longer counts
-- for a proposal, and does again when that is undone.
CREATE VIEW decision_replaces AS
    SELECT id AS decision_id,supersedes AS replaces FROM decisions WHERE supersedes IS NOT NULL
    UNION ALL SELECT r.decision_id,r.retires FROM decision_retires r
    JOIN decisions d ON d.id=r.decision_id JOIN decisions old ON old.id=r.retires
    WHERE d.status<>'proposed' OR old.status='active';

-- Links a proposal brings once it is active; until then no plan shows them.
-- One the person took off (not linked) also keeps the link of a replaced
-- decision from carrying over.
CREATE TABLE decision_links (
    decision_id uuid REFERENCES decisions ON DELETE CASCADE,
    feature_id uuid REFERENCES features ON DELETE CASCADE,
    linked boolean NOT NULL DEFAULT true,
    PRIMARY KEY (decision_id,feature_id)
);
CREATE INDEX feature_decisions_decision ON feature_decisions(decision_id);

-- The features a decision is linked to, or would be once it is active.
CREATE FUNCTION decision_features(decision uuid) RETURNS TABLE (feature_id uuid) LANGUAGE sql STABLE AS $$
    SELECT f.feature_id FROM feature_decisions f WHERE f.decision_id=decision
    UNION SELECT l.feature_id FROM decision_links l JOIN decisions d ON d.id=l.decision_id
    WHERE l.decision_id=decision AND l.linked AND d.status='proposed'
    UNION SELECT f.feature_id FROM decision_replaces r JOIN decisions d ON d.id=r.decision_id
    JOIN feature_decisions f ON f.decision_id=r.replaces
    WHERE r.decision_id=decision AND d.status='proposed' AND NOT EXISTS(SELECT FROM decision_links l
        WHERE l.decision_id=decision AND l.feature_id=f.feature_id AND NOT l.linked)
$$;

CREATE FUNCTION decision_feature_refs(decision uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_agg(jsonb_build_object('id',f.id,'number',n.number,'title',f.title) ORDER BY n.number)
    FROM decision_features(decision) l JOIN features f ON f.id=l.feature_id JOIN feature_numbers n ON n.feature_id=f.id
$$;

CREATE FUNCTION decision_replaces_refs(decision uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_agg(jsonb_build_object('id',p.id,'number',n.number,'title',decision_title(p.body)) ORDER BY n.number)
    FROM decision_replaces r JOIN decisions p ON p.id=r.replaces JOIN decision_numbers n ON n.decision_id=p.id
    WHERE r.decision_id=decision
$$;

-- A person changed the stream, the links or the later mark: a correction to
-- the filing, not to the decision.
ALTER TABLE decision_submissions ADD COLUMN refiled boolean NOT NULL DEFAULT false;
UPDATE decision_submissions s SET refiled=true FROM decisions d
WHERE d.id=s.decision_id AND d.stream_id IS DISTINCT FROM s.stream_id;

-- As in 0090, with the links, every decision it replaces and the later mark.
CREATE OR REPLACE FUNCTION decision_submission_item(decision uuid, reader text) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_strip_nulls(jsonb_build_object('status',d.status,'outcome',s.outcome,'ended',s.ended,
        'words',CASE WHEN s.login=reader THEN s.words END,'unjudged',s.unjudged,
        'lasting',round(s.lasting::numeric*100)::int,'score',round(s.score::numeric*100)::int,
        'waiting',CASE WHEN s.outcome='asked' AND d.status='proposed' THEN true END,
        'can_undo',CASE WHEN s.outcome='noted' AND d.status='active' THEN true END,
        'body',CASE WHEN d.status='proposed' THEN d.body END,
        'stream',(SELECT t.name FROM streams t WHERE t.id=d.stream_id),
        'later',CASE WHEN d.later THEN true END,
        'features',decision_feature_refs(d.id),
        'replaces',decision_replaces_refs(d.id)))
    FROM decision_submissions s JOIN decisions d ON d.id=s.decision_id WHERE d.id=decision
$$;
