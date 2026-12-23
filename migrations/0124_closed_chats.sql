-- Closing a chat deletes the files people added to it.
ALTER TABLE conversations ADD COLUMN closed_at timestamptz;
