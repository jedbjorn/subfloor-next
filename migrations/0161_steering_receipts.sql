-- Restarting the same turn can recover a queued message. A message
-- already sent to a provider may have taken effect before the server
-- lost its acknowledgement. Leave that one for the person to assess.
CREATE OR REPLACE FUNCTION close_live_input() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status<>'blocked' OR NEW.cancel_requested THEN
        NEW.resume_at := NULL;
    END IF;
    IF NOT NEW.cancel_requested AND (NEW.resume_at IS NOT NULL OR (OLD.status='running' AND NEW.status='queued')) THEN
        NEW.input_open := false;
        IF NEW.delivery IS NOT NULL THEN
            NEW.live_message := '';
        END IF;
        UPDATE run_inputs SET status='unconfirmed' WHERE run_id=NEW.id AND status='sending';
    ELSIF OLD.input_open AND (NOT NEW.input_open OR NEW.status <> 'running' OR NEW.cancel_requested) THEN
        NEW.input_open := false;
        NEW.live_message := '';
        UPDATE run_inputs SET status=CASE WHEN status='pending' THEN 'missed' ELSE 'unconfirmed' END
            WHERE run_id=NEW.id AND status IN ('pending','sending');
    ELSIF NEW.status NOT IN ('queued','running') THEN
        UPDATE run_inputs SET status='missed' WHERE run_id=NEW.id AND status='pending';
    END IF;
    RETURN NEW;
END $$;
