-- Closing a chat deletes the files people added to it.
ALTER TABLE conversations ADD COLUMN closed_at timestamptz;

-- Work that comes back to a closed chat, such as an answer from another role
-- or a finished job, opens it again.
CREATE FUNCTION reopen_chat() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE conversations SET closed_at=NULL WHERE id=NEW.conversation_id AND closed_at IS NOT NULL;
    RETURN NULL;
END $$;
CREATE TRIGGER runs_reopen_chat AFTER INSERT ON runs FOR EACH ROW EXECUTE FUNCTION reopen_chat();
