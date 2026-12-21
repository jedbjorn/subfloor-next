-- In-app updates of this server: the latest check, the version the owner
-- has seen (the drawer's notice is once per version) and the outcome of the
-- last update, shown once. Messages are fixed text chosen by these codes.
CREATE TABLE server_update (
    id boolean PRIMARY KEY DEFAULT true CHECK (id),
    checked_at timestamptz,
    problem text CHECK (problem IN ('unreachable','invalid','platform','branch','diverged')),
    -- A release version (archives) or the upstream's short revision (clones).
    available text CHECK (char_length(available) <= 64),
    commits integer CHECK (commits > 0),
    seen text CHECK (char_length(seen) <= 64),
    outcome text CHECK (outcome IN ('updated','current','cancelled','busy','dirty','diverged','branch',
        'checksum','invalid','unreachable','platform','database','build','undone','other','failed')),
    outcome_at timestamptz,
    outcome_shown boolean NOT NULL DEFAULT true
);
INSERT INTO server_update DEFAULT VALUES;
