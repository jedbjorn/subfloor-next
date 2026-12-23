-- OpenCode takes an effort natively (its session option of that name), with
-- its own levels for each model.
ALTER TABLE model_presets
    DROP CONSTRAINT model_presets_provider_check,
    ADD CONSTRAINT model_presets_provider_check CHECK (
        provider IN ('codex','claude') OR
        (provider='opencode' AND role IN ('DEV','ADM') AND model IS NOT NULL AND fallback IS NULL)
    );
ALTER TABLE runs
    DROP CONSTRAINT runs_provider_check,
    ADD CONSTRAINT runs_provider_check CHECK (
        provider IN ('codex','claude') OR
        (provider='opencode' AND model IS NOT NULL
         AND lead_policy IS NULL AND NOT wake_on_jobs AND job_parent IS NULL)
    );
ALTER TABLE route_overrides
    DROP CONSTRAINT route_overrides_opencode_dev,
    ADD CONSTRAINT route_overrides_opencode_dev CHECK (provider<>'opencode' OR role='DEV');
