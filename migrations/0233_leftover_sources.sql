ALTER TABLE worktree_leftovers ADD COLUMN source text NOT NULL DEFAULT 'cleanup';
ALTER TABLE standstills ADD COLUMN step_id uuid REFERENCES runs ON DELETE CASCADE;
UPDATE standstills SET state='closed' WHERE kind='chat_stall' AND state='open';
