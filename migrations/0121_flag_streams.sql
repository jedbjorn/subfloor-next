-- Every flag belongs to a feature stream. With a feature it is the feature's;
-- `stream_id` is the flag's own, for one without. Flags from before have none
-- until PLN or a person files them. Defaults only: no row is rewritten, so an
-- import that can still be undone reads as before.
ALTER TABLE flags
    ADD COLUMN stream_id uuid,
    -- Who is next: a person, an agent, or something outside the project.
    ADD COLUMN next_up text NOT NULL DEFAULT 'agent' CHECK (next_up IN ('you','agent','outside')),
    -- What a role other than PLN says became of it. PLN closes.
    ADD COLUMN reported text CHECK (reported IN ('fixed','duplicate')),
    ADD CONSTRAINT flags_stream_fkey FOREIGN KEY (project_id,stream_id)
        REFERENCES streams(project_id,id) ON DELETE SET NULL (stream_id);
CREATE INDEX stream_flags ON flags(project_id,stream_id) WHERE stream_id IS NOT NULL;

-- The stream each flag counts for.
CREATE VIEW flag_streams AS
    SELECT g.id AS flag_id,g.project_id,coalesce(f.stream_id,g.stream_id) AS stream_id
    FROM flags g LEFT JOIN features f ON f.id=g.feature_id AND f.project_id=g.project_id;

-- What an agent reads after a flag's title: how urgent, who is next, and
-- whether a role already says it is done.
CREATE FUNCTION flag_marks(f flags) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE WHEN f.priority<>'medium' THEN ' · '||f.priority||' priority' ELSE '' END
        ||CASE WHEN f.resolved THEN '' ELSE
            CASE f.next_up WHEN 'you' THEN ' · waits for the person' WHEN 'outside' THEN ' · waits for something outside' ELSE '' END
            ||coalesce(' · reported '||f.reported||', PLN closes it','') END
$$;
