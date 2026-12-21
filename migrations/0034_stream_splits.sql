-- A private draft belongs to the originating Ask, never to the shared plan.
-- Reserve it in the same transaction as the conversation and run receipt.
CREATE TABLE stream_splits (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
    stream_id uuid NOT NULL,
    snapshot jsonb NOT NULL,
    children jsonb
);
CREATE INDEX splits_by_stream ON stream_splits(stream_id);

-- Only leaves are eligible. One extra card detects overflow without ever
-- asking PLN to partition a partial list. Revisions detect even edits to
-- fields outside the short summary shown to PLN.
CREATE FUNCTION stream_split_snapshot(project uuid, stream uuid) RETURNS jsonb
LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object('name',s.name,'purpose',s.purpose,'features',ARRAY(
        SELECT jsonb_build_object('id',id,'revision',revision,'title',title,
                                  'summary',left(summary,180))
        FROM features WHERE project_id=project AND stream_id=stream ORDER BY id LIMIT 81
    ))
    FROM streams s WHERE s.project_id=project AND s.id=stream
      AND NOT EXISTS(SELECT FROM streams WHERE project_id=project AND parent_id=stream)
$$;
