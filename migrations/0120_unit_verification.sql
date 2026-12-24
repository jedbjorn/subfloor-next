-- How a unit is seen working, as PLN planned it: on a throwaway machine, or
-- only in production. Empty where it says nothing.
ALTER TABLE work_items ADD COLUMN verify text NOT NULL DEFAULT '';

-- What a unit's own DEV and REV are told to do.
CREATE FUNCTION unit_task(w work_items) RETURNS text LANGUAGE sql IMMUTABLE AS
$$ SELECT w.task||CASE WHEN w.verify='' THEN '' ELSE E'\n\nHow it is verified: '||w.verify END $$;
