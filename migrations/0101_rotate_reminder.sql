-- An optional reminder to rotate a key this many days after its last rotation.
ALTER TABLE vault_entries ADD COLUMN rotate_days int CHECK (rotate_days BETWEEN 1 AND 3650);
