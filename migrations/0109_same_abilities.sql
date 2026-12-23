-- Advice from another model in every role's Build and Ask, on any harness,
-- several at once (src/helpers.rs).
ALTER TABLE runs DROP CONSTRAINT IF EXISTS runs_check1,
    DROP CONSTRAINT IF EXISTS runs_mixed_helpers,
    ADD CONSTRAINT runs_mixed_helpers CHECK (
        mixed_helpers IS NULL OR jsonb_array_length(mixed_helpers->'choices') BETWEEN 1 AND 3);

CREATE OR REPLACE FUNCTION close_consultation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT NEW.input_open OR NEW.cancel_requested OR NEW.status<>'running' THEN
        NEW.mixed_helpers := jsonb_set(NEW.mixed_helpers,'{calls}',(
            SELECT coalesce(jsonb_agg(CASE WHEN call->>'status'='running' THEN call || jsonb_build_object(
                'status','cancelled','reason','The turn stopped before the helper finished.')
                ELSE call END ORDER BY n),'[]')
            FROM jsonb_array_elements(NEW.mixed_helpers->'calls') WITH ORDINALITY c(call,n)));
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER stop_consultation ON runs;
CREATE TRIGGER stop_consultation BEFORE UPDATE OF status,input_open,cancel_requested ON runs
    FOR EACH ROW WHEN (OLD.mixed_helpers IS NOT NULL)
    EXECUTE FUNCTION close_consultation();

-- OpenCode takes a job follow-up like the other harnesses.
ALTER TABLE runs
    DROP CONSTRAINT runs_provider_check,
    ADD CONSTRAINT runs_provider_check CHECK (
        provider IN ('codex','claude') OR (provider='opencode' AND model IS NOT NULL));
