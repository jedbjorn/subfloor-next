-- Only the Codex side of a preset can follow releases. A fresh enrollment
-- on every save lets a refresh ignore edits made while the CLI was running.
ALTER TABLE model_presets ADD COLUMN follow_revision uuid;
CREATE INDEX model_family_enrollment ON model_presets (login, project_id)
    WHERE follow_revision IS NOT NULL;

-- Keep the latest explicit refresh in the private Codex cache. Only the
-- original project membership can see its part, even after rejoining.
CREATE FUNCTION family_receipt(o operators) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN o.codex_cache ? 'families' THEN
        ((o.codex_cache->'families') - 'entries') || jsonb_build_object(
            'following',count(*),
            'held',count(*) FILTER (WHERE e ? 'held'),
            'changed',coalesce(jsonb_agg((e - 'grant') || jsonb_build_object(
                'project',p.id,'name',p.name) ORDER BY ordinal) FILTER (WHERE e ? 'after'), '[]'::jsonb))
        END
    FROM jsonb_array_elements(o.codex_cache#>'{families,entries}') WITH ORDINALITY AS rows(e,ordinal)
    JOIN members m ON m.login=o.login AND m.grant_id=(e->>'grant')::uuid
    JOIN projects p ON p.id=m.project_id
$$;

-- A metadata-only opt-in keeps the current reviewer and authorization.
-- Continue to invalidate the event revision on every route edit.
DROP TRIGGER disarm_event_reviewer ON model_presets;
CREATE TRIGGER disarm_event_reviewer AFTER INSERT OR DELETE OR
    UPDATE OF project_id,login,role,workload,provider,model,effort,fallback ON model_presets
    FOR EACH ROW EXECUTE FUNCTION disarm_maintenance_events();
