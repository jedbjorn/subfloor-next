-- Where a secret was seen is kept in a few words, and up to now a key of
-- some issuers (GitLab, Stripe, npm and others) stayed readable in them.
-- The host cleans the kept ones once at its next start (exposure::tidy).
ALTER TABLE exposure_findings ADD COLUMN tidy boolean NOT NULL DEFAULT false;
ALTER TABLE exposure_findings ALTER COLUMN tidy SET DEFAULT true;
