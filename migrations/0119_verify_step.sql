-- Finished work is verified on a running copy before it is merged: a step of
-- its own on a DEV seat (src/delivery/verify.rs).
ALTER TABLE runs DROP CONSTRAINT IF EXISTS runs_step_check;
ALTER TABLE runs ADD CONSTRAINT runs_step_check CHECK (step IN
    ('plan','assess','develop','unit','check','review','repair','sync','verify','conclude','liberties','settle'));

ALTER TABLE model_usage DROP CONSTRAINT IF EXISTS model_usage_step_check;
ALTER TABLE model_usage ADD CONSTRAINT model_usage_step_check CHECK (
    step IN ('plan','lead','review','repair','recheck','repair2','recheck2','verification','conclusion','liberties',
             'unit1','unit2','unit3','unit4','unit5','unit6','unit7','unit8','unit9','unit10')
);
