-- How often a turn called its tools, by what for: read, search, edit, run and
-- app. Null in rows from before, and where nothing ran.
ALTER TABLE model_usage ADD COLUMN calls jsonb;

-- Two of those together, for a row that several turns add to.
CREATE FUNCTION add_calls(a jsonb, b jsonb) RETURNS jsonb LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN a IS NULL THEN b WHEN b IS NULL THEN a ELSE (
        SELECT jsonb_object_agg(kind,coalesce((a->>kind)::bigint,0)+coalesce((b->>kind)::bigint,0))
        FROM (SELECT jsonb_object_keys(a||b) AS kind) kinds) END
$$;

-- A mini-sprint ends without a turn of PLN: its spec is frozen, and there is
-- no guide.
ALTER TABLE delivery_documents ALTER COLUMN doc_id DROP NOT NULL;
