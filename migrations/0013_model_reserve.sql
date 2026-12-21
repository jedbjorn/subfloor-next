-- A chosen preset is immutable for a queued assignment. Fallbacks are
-- opt-in, per person and project. A handoff keeps the original routing rule.
ALTER TABLE model_presets ADD COLUMN fallback jsonb;
ALTER TABLE runs ADD COLUMN lead_policy jsonb, ADD COLUMN route_reason text;

-- Store allowlisted percentages only. Individual CLI notifications may
-- update one window without replacing other windows on the same account.
CREATE TABLE rate_windows (
    login text NOT NULL REFERENCES operators ON DELETE CASCADE,
    provider text NOT NULL CHECK (provider IN ('codex','claude')),
    bucket text NOT NULL,
    minutes integer NOT NULL CHECK (minutes >= 0),
    used double precision NOT NULL CHECK (used >= 0 AND used <= 100),
    reset_at bigint,
    checked_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (login,provider,bucket,minutes)
);

INSERT INTO rate_windows(login,provider,bucket,minutes,used,reset_at,checked_at)
    SELECT o.login,'codex',w.bucket,coalesce(w.minutes,0),w.used,w.reset,o.codex_checked_at
    FROM operators o CROSS JOIN LATERAL jsonb_to_recordset(o.codex_cache->'windows')
      AS w(bucket text,minutes int,used double precision,reset bigint)
    WHERE w.used IS NOT NULL AND o.codex_checked_at IS NOT NULL
    ON CONFLICT DO NOTHING;
UPDATE operators SET codex_cache=codex_cache-'windows' WHERE codex_cache IS NOT NULL;
