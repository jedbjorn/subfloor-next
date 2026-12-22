-- The limits the operator reviewed on 22 December 2026.

-- Role messages up to 16 KiB (src/messages.rs).
ALTER TABLE role_messages DROP CONSTRAINT role_messages_body_check,
    ADD CONSTRAINT role_messages_body_check CHECK (octet_length(body) BETWEEN 1 AND 16384);

-- PLN reviews a stream of any size for a split (src/planning/splits.rs).
CREATE OR REPLACE FUNCTION stream_split_snapshot(project uuid, stream uuid) RETURNS jsonb
LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object('name',s.name,'purpose',s.purpose,'features',ARRAY(
        SELECT jsonb_build_object('id',id,'revision',revision,'title',title,
                                  'summary',left(summary,180))
        FROM features WHERE project_id=project AND stream_id=stream ORDER BY id
    ))
    FROM streams s WHERE s.project_id=project AND s.id=stream
      AND NOT EXISTS(SELECT FROM streams WHERE project_id=project AND parent_id=stream)
$$;
