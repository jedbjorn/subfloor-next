-- Agents keep a snapshot box's images current while they work: a lease can
-- save the box as the machine's Fresh image or its project's Ready one.
ALTER TABLE box_leases
    -- The image being written now. The phase is `preparing` meanwhile.
    ADD COLUMN saving text CHECK (saving IN ('fresh','ready')),
    -- How the last save of this lease ended: {image, gen} or {image, message}.
    ADD COLUMN saved jsonb,
    -- The Fresh generation this box is built on.
    ADD COLUMN base_gen integer;
