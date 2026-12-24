-- The open Dependabot pull requests that update an alert's package, as of the
-- last complete sync. NULL until then: any open one may.
ALTER TABLE maintenance_items ADD COLUMN covered_by integer[];
