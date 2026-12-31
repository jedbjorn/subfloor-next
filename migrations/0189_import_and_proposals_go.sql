-- The v1 import is gone, and with it the last source of a proposed decision.
-- What an import brought stays: `legacy_items` still tells whose decision has
-- no known decider and which documents are task lists.

-- One nobody accepted was never in force and is not now. It reads as retired.
UPDATE decisions SET status='obsolete',revision=revision+1 WHERE status='proposed';
ALTER TABLE decisions DROP CONSTRAINT decisions_status_check,
    ADD CONSTRAINT decisions_status_check CHECK (status IN ('active','superseded','obsolete'));

CREATE OR REPLACE VIEW decision_replaces AS
    SELECT id AS decision_id,supersedes AS replaces FROM decisions WHERE supersedes IS NOT NULL
    UNION ALL SELECT decision_id,retires FROM decision_retires;

-- Only a proposal had links that waited for it.
CREATE OR REPLACE FUNCTION decision_feature_refs(decision uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_agg(jsonb_build_object('id',f.id,'number',n.number,'title',f.title) ORDER BY n.number)
    FROM feature_decisions l JOIN features f ON f.id=l.feature_id JOIN feature_numbers n ON n.feature_id=f.id
    WHERE l.decision_id=decision
$$;
DROP FUNCTION decision_features(uuid);
DROP FUNCTION decision_replaces_refs(uuid);
DROP TABLE decision_links;

-- What only undo, a newer export and the receipt read.
DROP TRIGGER legacy_invited ON project_invitations;
DROP TRIGGER legacy_joined ON members;
DROP FUNCTION legacy_shared();
DROP VIEW legacy_number_sources;
DROP TABLE legacy_numbers;
DROP INDEX latest_legacy_import;
ALTER TABLE legacy_imports DROP COLUMN token,DROP COLUMN project_stamp,DROP COLUMN fingerprint,DROP COLUMN shared;
ALTER TABLE legacy_items DROP COLUMN digest;
