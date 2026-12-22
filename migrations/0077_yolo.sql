-- YOLO: a sprint or mini-sprint launched to deliver without stopping to ask.
-- The setting lives in the work's record (runs.delivery->'yolo'), so every
-- step and a restart read it. Each model step hands the liberties it took to
-- the host, stored on its own row; before the work settles one cheap
-- read-only step checks them against the final diff.
ALTER TABLE runs DROP CONSTRAINT runs_step_check;
ALTER TABLE runs ADD CONSTRAINT runs_step_check CHECK (step IN
    ('plan','assess','develop','unit','check','review','repair','conclude','liberties','settle'));
-- The liberties a step's final reply declared: [{what,where,why}], at most 20.
ALTER TABLE runs ADD COLUMN liberties jsonb CHECK (liberties IS NULL OR jsonb_typeof(liberties)='array');

ALTER TABLE model_usage DROP CONSTRAINT model_usage_step_check;
ALTER TABLE model_usage ADD CONSTRAINT model_usage_step_check CHECK (
    step IN ('plan','lead','review','repair','recheck','repair2','recheck2','conclusion','liberties',
             'unit1','unit2','unit3','unit4','unit5','unit6','unit7','unit8','unit9','unit10')
);
