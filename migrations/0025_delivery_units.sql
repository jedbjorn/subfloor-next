-- An edit belongs to one dispatch, even if several DEV turns use the same
-- conversation and the same provider thread.
ALTER TABLE run_inputs ADD COLUMN unit integer
    CHECK (unit IS NULL OR (unit BETWEEN 1 AND 5 AND stage = 'development' AND round = 1));

ALTER TABLE model_usage DROP CONSTRAINT model_usage_step_check;
ALTER TABLE model_usage ADD CONSTRAINT model_usage_step_check CHECK (
    step IN ('plan','lead','review','repair','recheck','repair2','recheck2','conclusion',
             'unit1','unit2','unit3','unit4','unit5')
);

-- Host interruption, cancellation and credential loss can bypass the normal
-- unit checkpoint. End the single active unit with the run, including during
-- startup recovery. Never infer that its unobserved edits succeeded.
CREATE FUNCTION stop_delivery_unit() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    idx integer := (NEW.delivery->>'active_unit')::integer - 1;
    item jsonb := NEW.delivery->'units'->idx;
BEGIN
    NEW.delivery := jsonb_set(NEW.delivery - 'active_unit', ARRAY['units',idx::text],
        item || jsonb_build_object('state','stopped','ended_ms',CASE WHEN NOT NEW.interrupted THEN run_ms(coalesce(NEW.finished_at,clock_timestamp())) END));
    RETURN NEW;
END $$;
CREATE TRIGGER stop_delivery_unit BEFORE UPDATE OF status ON runs
    FOR EACH ROW WHEN (OLD.status='running' AND NEW.status<>'running' AND NEW.delivery->>'active_unit' IS NOT NULL)
    EXECUTE FUNCTION stop_delivery_unit();
