-- A checkout sent even once rules out publishing the guest as shared Fresh.
-- Existing loans might already have received one.
ALTER TABLE box_leases ADD COLUMN checkout boolean NOT NULL DEFAULT true;
ALTER TABLE box_leases ALTER COLUMN checkout SET DEFAULT false;
CREATE INDEX test_file_copies_machine ON test_file_copies (machine_id);

-- Keep earlier Ready images private and recorded, but never let a loan
-- quietly undo a change to the working system image.
CREATE VIEW box_current_ready AS
    SELECT r.* FROM box_images r JOIN box_images f USING (machine_id)
    WHERE r.kind='ready' AND r.state='current'
      AND f.kind='fresh' AND f.state='current' AND r.base_gen=f.gen;
