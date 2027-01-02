ALTER TABLE box_leases ADD COLUMN checkout_commit text;
ALTER TABLE outputs DROP CONSTRAINT outputs_kind_check;
ALTER TABLE outputs ADD CONSTRAINT outputs_kind_check
    CHECK (kind IN ('video','image','markdown','deck','archive'));
