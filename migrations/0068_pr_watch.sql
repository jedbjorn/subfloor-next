-- The PR watcher: each open pull request the host opened is read by number
-- on its own schedule. The schedule and the last reading live on the row,
-- so a restart resumes where it stopped. A NULL head_seen_at is a row the
-- watcher has not adopted yet; it reads it soon after it was opened.
ALTER TABLE pull_requests
    ADD COLUMN observed_head text CHECK (observed_head ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    ADD COLUMN head_seen_at timestamptz,
    ADD COLUMN ci_state text NOT NULL DEFAULT 'pending'
        CHECK (ci_state IN ('pending','red','green','none')),
    ADD COLUMN ci_head text CHECK (ci_head ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    -- {"total": n, "done": n, "failing": [names]} for ci_head.
    ADD COLUMN ci_checks jsonb NOT NULL DEFAULT '{"total":0,"done":0,"failing":[]}',
    ADD COLUMN mergeable_state text
        CHECK (mergeable_state IN ('clean','dirty','blocked','behind','unstable','has_hooks','draft')),
    ADD COLUMN next_poll_at timestamptz,
    ADD COLUMN last_read_at timestamptz,
    ADD COLUMN last_ok_at timestamptz,
    -- Set while reads fail. access_lost parks the row (no next_poll_at) until
    -- the project's GitHub binding revision differs from parked_revision or
    -- the owner asks again.
    ADD COLUMN failure_class text CHECK (failure_class IN ('unreachable','rate_limited','access_lost')),
    ADD COLUMN failure_since timestamptz,
    ADD COLUMN failures integer NOT NULL DEFAULT 0 CHECK (failures >= 0),
    ADD COLUMN parked_revision bigint,
    ADD CONSTRAINT pull_requests_failure CHECK (
        (failure_class IS NULL) = (failure_since IS NULL)
        AND (parked_revision IS NULL OR failure_class = 'access_lost'));

CREATE INDEX pull_requests_due ON pull_requests(next_poll_at) WHERE next_poll_at IS NOT NULL;

-- What changed on a pull request, once per change. A reading equal to the
-- current value of its kind writes nothing. A red after a rerun at the same
-- head is a new transition, so the key is the change, not (state, head).
CREATE TABLE pr_transitions (
    id bigserial PRIMARY KEY,
    pull_request uuid NOT NULL REFERENCES pull_requests ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('checks','state','draft','head','mergeable')),
    value text NOT NULL,
    head_sha text NOT NULL CHECK (head_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    failing jsonb NOT NULL DEFAULT '[]',
    at timestamptz NOT NULL DEFAULT now(),
    CHECK (
        (kind = 'checks' AND value IN ('pending','red','green','none'))
        OR (kind = 'state' AND value IN ('open','closed','merged'))
        OR (kind = 'draft' AND value IN ('draft','ready'))
        OR (kind = 'head' AND value = head_sha)
        OR (kind = 'mergeable' AND value IN ('clean','dirty','blocked','behind','unstable','has_hooks','draft')))
);
CREATE INDEX pr_transitions_pull ON pr_transitions(pull_request, id);
