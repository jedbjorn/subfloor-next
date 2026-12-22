-- How much command access the coding harnesses get (src/commands.rs).
-- 'approve': Approve for me. The shell is on for editing work; the harness's
-- own reviewer or sandbox stops risky commands and the host asks the person.
-- 'full': Full access. No command approvals and no harness sandbox. The
-- credential mask, the vault and the key proxy stay in both.
-- A project with no choice follows the server default.
ALTER TABLE projects ADD COLUMN commands text CHECK (commands IN ('approve','full'));

CREATE TABLE command_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    mode text NOT NULL DEFAULT 'approve' CHECK (mode IN ('approve','full'))
);
INSERT INTO command_settings DEFAULT VALUES;

-- The mode each run launched with and why: {"mode":..,"source":"project"|"server"|"yolo"}.
ALTER TABLE runs ADD COLUMN commands jsonb;
