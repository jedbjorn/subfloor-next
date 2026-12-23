-- A role without a saved preset runs on its default models, and OpenCode can
-- be one of them, in any role. Saved presets and queued work stay as they are.
ALTER TABLE model_presets
    DROP CONSTRAINT model_presets_provider_check,
    ADD CONSTRAINT model_presets_provider_check CHECK (
        provider IN ('codex','claude') OR
        (provider='opencode' AND model IS NOT NULL AND fallback IS NULL)
    );
ALTER TABLE runs
    DROP CONSTRAINT runs_provider_check,
    ADD CONSTRAINT runs_provider_check CHECK (
        provider IN ('codex','claude') OR
        (provider='opencode' AND model IS NOT NULL AND NOT wake_on_jobs AND job_parent IS NULL)
    );
ALTER TABLE route_overrides DROP CONSTRAINT IF EXISTS route_overrides_opencode_dev;
