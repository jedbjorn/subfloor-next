-- Checks entered or started by hand are gone. What a person recorded on one
-- stays in `acceptance_decisions` and is shown with it. Nothing records a
-- deployment any more, so nothing announces one.
DROP VIEW maintenance_deployment_signals;

-- The checks the watcher last saw on a pull request, as
-- [{"source","issuer","name"}]: what an admin chooses required CI from.
ALTER TABLE pull_requests ADD COLUMN ci_seen jsonb NOT NULL DEFAULT '[]';

-- A pull request merged on GitHub is followed like one the host merged. No
-- word in the app allowed that merge.
ALTER TABLE merges ALTER COLUMN grant_id DROP NOT NULL;

-- A Dependabot pull request that REV approved as it is gets watched too. The
-- host didn't open it, so it has no branch of the host's: one row each, for
-- the work that verified it last.
ALTER TABLE pull_requests ALTER COLUMN branch DROP NOT NULL;
CREATE UNIQUE INDEX pull_requests_theirs ON pull_requests(project_id,lower(repository),number)
    WHERE branch IS NULL;
