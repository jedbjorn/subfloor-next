ALTER TABLE runs ADD COLUMN input_open boolean NOT NULL DEFAULT false;
ALTER TABLE runs ADD COLUMN live_message text NOT NULL DEFAULT '';
CREATE TABLE run_inputs (
    id uuid NOT NULL,
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    position bigint GENERATED ALWAYS AS IDENTITY,
    body text NOT NULL,
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending','sending','accepted','missed','unconfirmed')),
    created_at timestamptz NOT NULL DEFAULT now(),
    accepted_at timestamptz,
    PRIMARY KEY (run_id,id)
);
CREATE INDEX run_input_order ON run_inputs(run_id,position);
-- Cancellation, timeouts and process loss can bypass normal protocol shutdown.
-- Never replay a message when delivery was ambiguous.
CREATE FUNCTION close_live_input() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.input_open AND (NOT NEW.input_open OR NEW.status <> 'running' OR NEW.cancel_requested) THEN
        NEW.input_open := false;
        NEW.live_message := '';
        UPDATE run_inputs SET status=CASE WHEN status='pending' THEN 'missed' ELSE 'unconfirmed' END
            WHERE run_id=NEW.id AND status IN ('pending','sending');
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER end_steering BEFORE UPDATE OF status,input_open,cancel_requested ON runs
    FOR EACH ROW EXECUTE FUNCTION close_live_input();
