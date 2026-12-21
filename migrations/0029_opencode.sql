-- OpenCode is a manually selected lead. Quota readings and fallback routing
-- remain limited to the providers with a supported usage contract.
ALTER TABLE model_presets
    DROP CONSTRAINT model_presets_provider_check,
    ADD CONSTRAINT model_presets_provider_check CHECK (
        provider IN ('codex','claude') OR
        (provider='opencode' AND role IN ('DEV','ADM') AND model IS NOT NULL
         AND effort IS NULL AND fallback IS NULL)
    ),
    ADD CHECK (fallback->>'provider' IS DISTINCT FROM 'opencode');

ALTER TABLE runs
    DROP CONSTRAINT runs_provider_check,
    ADD CONSTRAINT runs_provider_check CHECK (
        provider IN ('codex','claude') OR
        (provider='opencode' AND model IS NOT NULL AND effort IS NULL
         AND lead_policy IS NULL AND NOT wake_on_jobs AND job_parent IS NULL)
    );
