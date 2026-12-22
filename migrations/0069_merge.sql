-- Merge authority and the host's merges. A grant is the operator's own word:
-- naming one pull request, or launching a sprint with "Merge approved units".
-- Nothing a model writes can create one. A grant stays live until revoked;
-- each merge records the grant it used.
CREATE TABLE merge_grants (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('pr','sprint')),
    pr_id uuid REFERENCES pull_requests ON DELETE CASCADE,
    sprint_run_id uuid REFERENCES runs ON DELETE CASCADE,
    -- The bound repository when the grant was given: a rebind ends it.
    repository text NOT NULL,
    granted_by text NOT NULL,
    granted_at timestamptz NOT NULL DEFAULT now(),
    via text NOT NULL CHECK (via IN ('button','cli','chat','launch')),
    request_id uuid,
    revoked_at timestamptz,
    revoked_by text,
    CHECK ((kind = 'pr') = (pr_id IS NOT NULL) AND (kind = 'sprint') = (sprint_run_id IS NOT NULL)),
    CHECK ((revoked_at IS NULL) = (revoked_by IS NULL))
);
CREATE UNIQUE INDEX merge_grants_live_pr ON merge_grants(pr_id) WHERE revoked_at IS NULL AND kind = 'pr';
CREATE UNIQUE INDEX merge_grants_live_sprint ON merge_grants(sprint_run_id)
    WHERE revoked_at IS NULL AND kind = 'sprint';
CREATE UNIQUE INDEX merge_grants_request ON merge_grants(project_id, granted_by, request_id)
    WHERE request_id IS NOT NULL;

-- One merge per pull request. 'merging' is written before the merge call and
-- 'merged' once GitHub confirms it, so a restart in between reads the pull
-- request first and records what GitHub already did. The follow-up columns
-- are filled in order: branch deleted, base fetched, checkout, integration.
CREATE TABLE merges (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    pull_request uuid NOT NULL UNIQUE REFERENCES pull_requests ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    grant_id uuid NOT NULL REFERENCES merge_grants,
    head_sha text NOT NULL CHECK (head_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    tree text NOT NULL CHECK (tree ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    -- What CI said at the head when the merge was decided, under the policy.
    ci text NOT NULL CHECK (ci IN ('off','green','none','advisory_red','advisory_pending','unknown')),
    -- false when someone merged it on GitHub while the grant was live.
    by_host boolean NOT NULL DEFAULT true,
    state text NOT NULL CHECK (state IN ('merging','merged')),
    merge_sha text CHECK (merge_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    decided_at timestamptz NOT NULL DEFAULT now(),
    merged_at timestamptz,
    branch_deleted boolean NOT NULL DEFAULT false,
    base_sha text CHECK (base_sha ~ '^([0-9a-f]{40}|[0-9a-f]{64})$'),
    checkout text CHECK (checkout IN ('updated','current','dirty','other_branch','diverged','filters','off','unavailable')),
    integration uuid,
    -- One line about a follow-up step that could not finish.
    note text,
    followed_at timestamptz,
    next_follow_at timestamptz,
    CHECK ((state = 'merged') = (merge_sha IS NOT NULL AND merged_at IS NOT NULL))
);
CREATE INDEX merges_follow ON merges(next_follow_at) WHERE followed_at IS NULL;

-- Why a granted pull request has not merged yet, in a code the screens turn
-- into a few words, plus GitHub's own reason when it gave one.
ALTER TABLE pull_requests
    ADD COLUMN merge_wait text CHECK (merge_wait IN ('checks_running','checks_failed','approval',
        'blocked','rule','behind','conflicted','head_moved','github','closed','binding','authority',
        'approval_changed','refused')),
    ADD COLUMN merge_reason text CHECK (length(merge_reason) <= 300),
    ADD COLUMN merge_next_at timestamptz,
    ADD COLUMN merge_checked_at timestamptz;
CREATE INDEX pull_requests_merge_due ON pull_requests(merge_next_at) WHERE merge_next_at IS NOT NULL;

-- After a merge, fast-forward a clean project checkout that is on the
-- default branch. On by default; a project admin can turn it off.
ALTER TABLE projects ADD COLUMN follow_checkout boolean NOT NULL DEFAULT true;

-- What the screens show about merging one pull request.
CREATE FUNCTION merge_view(pr uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'grant', (SELECT jsonb_build_object('id', g.id, 'kind', g.kind, 'by', g.granted_by,
                    'by_owner', g.granted_by = c.owner_login, 'via', g.via, 'at', run_ms(g.granted_at))
                  FROM merge_grants g
                  WHERE g.id = m.grant_id
                     OR (m.id IS NULL AND g.revoked_at IS NULL AND g.project_id = p.project_id
                         AND (g.pr_id = p.id OR g.sprint_run_id = p.run_id))
                  ORDER BY g.id = m.grant_id DESC, g.kind = 'pr' DESC, g.granted_at DESC LIMIT 1),
        'wait', CASE WHEN m.state IS DISTINCT FROM 'merged' THEN p.merge_wait END,
        'reason', CASE WHEN m.state IS DISTINCT FROM 'merged' THEN p.merge_reason END,
        'merge', CASE WHEN m.id IS NOT NULL THEN jsonb_build_object(
            'state', m.state, 'sha', m.merge_sha, 'at', run_ms(m.merged_at), 'by_host', m.by_host,
            'branch_deleted', m.branch_deleted, 'checkout', m.checkout, 'note', m.note,
            'integration', (SELECT jsonb_build_object('id', a.id, 'status', a.status)
                            FROM acceptance_checks a WHERE a.id = m.integration)) END)
    FROM pull_requests p LEFT JOIN merges m ON m.pull_request = p.id
    JOIN runs r ON r.id = p.run_id JOIN conversations c ON c.id = r.conversation_id
    WHERE p.id = pr
$$;
