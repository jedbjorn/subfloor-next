-- Keeping changes only the retention decision on the original snapshot.
-- Live drive proof and reclaimed bytes are never eligible.
ALTER TABLE outputs ADD COLUMN kept_at timestamptz
    CHECK (kept_at IS NULL OR (drive_round IS NULL AND bytes IS NOT NULL));

-- The regular sweep should skip even very old kept files.
DROP INDEX reclaim;
CREATE INDEX reclaim ON outputs(expires_at) WHERE kept_at IS NULL AND bytes IS NOT NULL;
CREATE INDEX kept_outputs ON outputs(kept_at) WHERE kept_at IS NOT NULL;

-- Keep media out of chat and listing reads. Passing an entire outputs row
-- here would force PostgreSQL to fetch the external bytea value.
CREATE FUNCTION output_info(id uuid, name text, kind text, expires_at timestamptz,
    kept_at timestamptz, drive_round integer, size integer, finished boolean)
RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'id',id, 'name',name, 'kind',kind, 'url','/api/outputs/'||id,
        'expires_at',expires_at, 'kept_at',kept_at, 'drive_round',drive_round,
        'deadline_passed',expires_at<=statement_timestamp(), 'expired',NOT live,
        'size',CASE WHEN live THEN size ELSE 0 END,
        'can_keep',live AND finished AND drive_round IS NULL)
    FROM (SELECT size IS NOT NULL AND
        (kept_at IS NOT NULL OR expires_at>statement_timestamp()) AS live) availability
$$;
