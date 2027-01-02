ALTER TABLE test_boxes ADD COLUMN last_seen timestamptz;

CREATE FUNCTION box_seen(value text)
RETURNS timestamptz LANGUAGE plpgsql STABLE STRICT AS $$
BEGIN
    RETURN value::timestamptz;
EXCEPTION WHEN invalid_datetime_format OR datetime_field_overflow THEN
    RETURN NULL;
END
$$;

CREATE FUNCTION box_sleep_note(seen timestamptz, linked boolean)
RETURNS text LANGUAGE sql STABLE AS $$
    SELECT 'Asleep or off, last seen ' ||
           coalesce(to_char(seen AT TIME ZONE 'UTC', 'HH24:MI') || ' UTC', 'unknown') || '. ' ||
           CASE WHEN linked THEN 'The server can start a powered-off VM. Wake a sleeping VM at its console.'
                ELSE 'Wake it at the machine or turn it on.' END
$$;
