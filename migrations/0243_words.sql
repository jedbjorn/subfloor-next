-- Keep matching finish lines saved before the wording changed.
CREATE OR REPLACE FUNCTION work_progress(kind text, status text, line text, project uuid) RETURNS text
LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN kind='sprint' AND status='blocked' AND
        (starts_with(line,'Configure a dev check and retry to verify the sprint.')
         OR starts_with(line,'No dev check ran for this sprint.')
         OR starts_with(line,'No saved check ran for this sprint.'))
    THEN CASE WHEN EXISTS(SELECT FROM projects WHERE id=project AND btrim(verify)<>'')
         THEN 'A saved check is configured now. Request a fresh check on the preserved candidate in the current environment.'
         ELSE 'Set up a saved check, then request a fresh check on the preserved candidate.' END
        || substr(line,strpos(line,'.')+1)
    ELSE line END
$$;
