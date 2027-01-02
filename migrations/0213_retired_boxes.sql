ALTER TABLE test_boxes ADD COLUMN retired_at timestamptz;
ALTER TABLE dev_machines ADD COLUMN forgotten_at timestamptz;

CREATE OR REPLACE VIEW pooled_machines AS
    SELECT machine_id AS id FROM test_boxes WHERE retired_at IS NULL
    UNION
    SELECT a.machine_id FROM box_aliases a JOIN test_boxes b ON b.machine_id=a.box_id
    WHERE b.retired_at IS NULL;
