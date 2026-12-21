-- Managed components: third-party programs the host installs and keeps
-- current on machines (first: dos-win-mcp on Windows). The server downloads
-- each pinned version once, verifies it and sends it over the runner.

-- One current pin per component and platform; earlier ones stay as history.
CREATE TABLE component_pins (
    id bigserial PRIMARY KEY,
    component text NOT NULL CHECK (component ~ '^[a-z0-9][a-z0-9-]{0,39}$'),
    platform text NOT NULL CHECK (platform IN ('linux','windows','macos')),
    version text NOT NULL CHECK (version ~ '^[0-9]{1,6}\.[0-9]{1,6}\.[0-9]{1,6}$'),
    sha256 text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
    size bigint NOT NULL CHECK (size > 0),
    signer text NOT NULL DEFAULT '',
    source text NOT NULL CHECK (source IN ('bundled','adopted')),
    -- 'bundled', 'auto' (a patch release) or the owner's login.
    pinned_by text NOT NULL,
    pinned_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    state text NOT NULL CHECK (state IN ('current','previous')),
    revision bigint NOT NULL DEFAULT 1
);
CREATE UNIQUE INDEX component_pins_current ON component_pins(component,platform) WHERE state='current';

-- The live release list as last read: a later minor or major waiting for the
-- owner's Use, and the last download problem as a fixed code.
CREATE TABLE component_listings (
    component text NOT NULL,
    platform text NOT NULL,
    checked_at timestamptz,
    newer text CHECK (newer ~ '^[0-9]{1,6}\.[0-9]{1,6}\.[0-9]{1,6}$'),
    problem text CHECK (problem IN ('unreachable','checksum','invalid')),
    problem_version text,
    PRIMARY KEY (component,platform)
);

-- Each install attempt on a machine, for audit and the attention item.
-- detail is a fixed message, never tool output.
CREATE TABLE component_installs (
    id bigserial PRIMARY KEY,
    machine_id uuid NOT NULL REFERENCES dev_machines ON DELETE CASCADE,
    component text NOT NULL,
    version text NOT NULL,
    outcome text NOT NULL CHECK (outcome IN ('installed','busy','failed','checksum','signer','elevated')),
    detail text NOT NULL DEFAULT '' CHECK (length(detail) <= 160),
    at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX component_installs_latest ON component_installs(machine_id,component,id DESC);
