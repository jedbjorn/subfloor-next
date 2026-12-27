-- One explicit request per guest. Queueing never takes an active lease away.
-- Once the reservation is held, the ordinary repair receipt owns the work.
ALTER TABLE test_boxes ADD COLUMN upkeep text CHECK (upkeep IN ('prepare','update','reboot'));

-- An old request must not follow an account, identity or reset mode change.
CREATE FUNCTION box_cancel_upkeep() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.upkeep = NULL;
    RETURN NEW;
END
$$;
CREATE TRIGGER box_cancel_upkeep BEFORE UPDATE ON test_boxes FOR EACH ROW
    WHEN (OLD.upkeep IS NOT NULL AND (NOT NEW.live OR
        (OLD.peer_id,OLD.account,OLD.platform,OLD.reset) IS DISTINCT FROM
        (NEW.peer_id,NEW.account,NEW.platform,NEW.reset)))
    EXECUTE FUNCTION box_cancel_upkeep();
