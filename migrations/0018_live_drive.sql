-- A trusted procedure belongs to one project and dev machine. Old assignments
-- never opt into an additional check or review on upgrade.
ALTER TABLE project_environments ADD COLUMN live_drive text NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN live_drive text NOT NULL DEFAULT '';

-- Only host-captured evidence carries a round. Ordinary developer outputs
-- remain separate even if an attachment has a similar name.
ALTER TABLE outputs ADD COLUMN drive_round integer CHECK (drive_round > 0);
