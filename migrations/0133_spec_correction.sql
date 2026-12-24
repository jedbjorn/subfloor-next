-- PLN corrects the spec of YOLO work that keeps failing its review, as a step
-- of its own (src/delivery/respec.rs).
ALTER TABLE runs DROP CONSTRAINT IF EXISTS runs_step_check;
ALTER TABLE runs ADD CONSTRAINT runs_step_check CHECK (step IN
    ('plan','assess','develop','unit','check','review','repair','respec','sync','verify','conclude','liberties','settle'));
