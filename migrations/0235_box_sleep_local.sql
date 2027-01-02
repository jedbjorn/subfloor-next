CREATE OR REPLACE FUNCTION box_sleep_note(seen timestamptz, linked boolean)
RETURNS text LANGUAGE sql STABLE AS $$
    SELECT 'Asleep or off, last seen ' ||
           coalesce(to_char(seen AT TIME ZONE current_setting('log_timezone'), 'HH24:MI')
                    || ' ' || current_setting('log_timezone'), 'unknown') || '. ' ||
           CASE WHEN linked THEN 'The server can start a powered-off VM. Wake a sleeping VM at its console.'
                ELSE 'Wake it at the machine or turn it on.' END
$$;
