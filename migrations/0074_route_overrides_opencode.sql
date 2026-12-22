-- OpenCode can take over a DEV seat mid-sprint, from the vault's model list.
ALTER TABLE route_overrides DROP CONSTRAINT route_overrides_provider_check;
ALTER TABLE route_overrides ADD CONSTRAINT route_overrides_provider_check
    CHECK (provider IN ('codex','claude','opencode'));
ALTER TABLE route_overrides ADD CONSTRAINT route_overrides_opencode_dev
    CHECK (provider<>'opencode' OR (role='DEV' AND effort IS NULL));
