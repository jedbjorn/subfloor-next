-- Optional assignment-local choices and at most five compact private receipts.
-- No prompts, answers, call IDs, native threads or credentials live here.
ALTER TABLE runs ADD COLUMN mixed_helpers jsonb CHECK (
    mixed_helpers IS NULL OR (
        kind='build' AND provider='codex' AND lead_policy IS NULL
        AND NOT wake_on_jobs AND job_parent IS NULL
        AND jsonb_array_length(mixed_helpers->'choices') BETWEEN 1 AND 3
        AND jsonb_array_length(mixed_helpers->'calls') <= 5
    )
);

-- A tool cannot outlive the DEV turn. Closing input, cancelling, losing the
-- worker or restarting the host can all bypass the normal tool response.
CREATE FUNCTION close_consultation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.mixed_helpers#>>'{calls,-1,status}'='running' AND
       (NOT NEW.input_open OR NEW.cancel_requested OR NEW.status<>'running') THEN
        NEW.mixed_helpers := jsonb_set(NEW.mixed_helpers,'{calls,-1}',
            (NEW.mixed_helpers#>'{calls,-1}') || jsonb_build_object(
                'status','cancelled','reason','The DEV turn stopped before the helper finished.'));
    END IF;
    -- The lead was ephemeral, even for an approved single-round delivery.
    NEW.session_id := NULL;
    RETURN NEW;
END $$;
CREATE TRIGGER stop_consultation BEFORE UPDATE OF status,input_open,cancel_requested,session_id ON runs
    FOR EACH ROW WHEN (OLD.mixed_helpers IS NOT NULL)
    EXECUTE FUNCTION close_consultation();
