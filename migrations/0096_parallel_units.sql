-- Units of a sprint that run side by side (src/conductor/parallel.rs). The
-- sprint's launch run stays the envelope: it plans, waits for its units and
-- concludes. Each unit that builds is reviewed work of its own, with its own
-- chat, worktree, branch, pull request, checks, review rounds and pauses.
ALTER TABLE runs
    -- The sprint and the unit this run builds.
    ADD COLUMN sprint_run uuid REFERENCES runs ON DELETE CASCADE,
    ADD COLUMN sprint_item bigint REFERENCES work_items ON DELETE CASCADE,
    -- The host launched it from the sprint's plan. A turn a person sends
    -- later in the unit's chat builds the unit too, but is theirs.
    ADD COLUMN sprint_launched boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT runs_sprint_unit CHECK ((sprint_run IS NULL)=(sprint_item IS NULL)
        AND (sprint_run IS NOT NULL OR NOT sprint_launched)
        AND (sprint_run IS NULL OR (parent_run IS NULL AND delivery IS NOT NULL AND kind='build')));
CREATE INDEX runs_sprint ON runs(sprint_run,created_at) WHERE sprint_run IS NOT NULL;

-- The sprints the conductor looks after between their steps.
CREATE INDEX parallel_sprints ON runs(created_at)
    WHERE kind='sprint' AND status IN ('running','blocked') AND delivery->>'parallel'='true';

ALTER TABLE work_items
    -- The run that builds this unit now.
    ADD COLUMN unit_run uuid REFERENCES runs ON DELETE SET NULL,
    -- What the unit waits for, in a few words for the sprint's page.
    ADD COLUMN waits text CHECK (length(waits)<=240);

-- The sprint whose "Merge approved units" covers this run's pull request: the
-- run itself, or the sprint that launched it as a unit, until that sprint is
-- cancelled. Work a person sends in a unit's chat waits for their own word.
CREATE FUNCTION granting_sprint(run uuid) RETURNS uuid LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN r.sprint_launched THEN s.id ELSE r.id END
    FROM runs r LEFT JOIN runs s ON s.id=r.sprint_run AND NOT s.cancel_requested
    WHERE r.id=run
$$;

CREATE OR REPLACE FUNCTION merge_view(pr uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'grant', (SELECT jsonb_build_object('id', g.id, 'kind', g.kind, 'by', g.granted_by,
                    'by_owner', g.granted_by = c.owner_login, 'via', g.via, 'at', run_ms(g.granted_at))
                  FROM merge_grants g
                  WHERE g.id = m.grant_id
                     OR (m.id IS NULL AND g.revoked_at IS NULL AND g.project_id = p.project_id
                         AND (g.pr_id = p.id OR g.sprint_run_id = granting_sprint(p.run_id)))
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

-- Cancelling a sprint cancels its units with their steps, also those paused
-- at a limit or a question. What is merged stays merged.
CREATE OR REPLACE FUNCTION cancel_steps() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE runs SET cancel_requested=true,
        status=CASE status WHEN 'running' THEN 'running' ELSE 'cancelled' END,
        progress=CASE status WHEN 'running' THEN 'Stopping…' ELSE 'Cancelled' END,
        question=CASE status WHEN 'blocked' THEN NULL ELSE question END,
        finished_at=CASE status WHEN 'running' THEN finished_at ELSE now() END
    WHERE sprint_run=NEW.id AND status IN ('queued','running','blocked') AND NOT cancel_requested;
    UPDATE runs SET cancel_requested=true,
        status=CASE status WHEN 'queued' THEN 'cancelled' ELSE status END,
        progress=CASE status WHEN 'queued' THEN 'Cancelled' ELSE 'Stopping…' END,
        finished_at=CASE status WHEN 'queued' THEN now() ELSE finished_at END
    WHERE parent_run=NEW.id AND status IN ('queued','running') AND NOT cancel_requested;
    RETURN NULL;
END $$;

-- A unit shares its sprint's number: "Sprint #12 · Unit 2".
ALTER TABLE work_labels ADD COLUMN unit integer CHECK (unit>0),
    DROP CONSTRAINT work_labels_project_id_owner_login_number_key;
CREATE UNIQUE INDEX work_labels_number ON work_labels(project_id,owner_login,number) WHERE unit IS NULL;
CREATE OR REPLACE FUNCTION assign_work_label() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE project uuid; owner text; assigned integer; part integer; name text;
BEGIN
    SELECT project_id,owner_login INTO STRICT project,owner
    FROM conversations WHERE id=NEW.conversation_id;
    IF NEW.sprint_item IS NOT NULL THEN
        SELECT w.unit,work_title(w.title),l.number INTO part,name,assigned FROM work_items w
        JOIN work_labels l ON l.run_id=w.run_id WHERE w.id=NEW.sprint_item;
    ELSIF NEW.kind IN ('build','sprint') THEN
        INSERT INTO work_counters VALUES(project,owner,1)
        ON CONFLICT (project_id,owner_login) DO UPDATE SET last_number=work_counters.last_number+1
        RETURNING last_number INTO assigned;
        name := work_title(NEW.prompt);
    END IF;
    INSERT INTO work_labels(project_id,owner_login,conversation_id,run_id,number,title,feature_ref,unit)
    VALUES(project,owner,NEW.conversation_id,NEW.id,assigned,
        CASE WHEN assigned IS NOT NULL THEN name END,
        feature_reference(project,NEW.feature_id),CASE WHEN assigned IS NOT NULL THEN part END);
    RETURN NULL;
END $$;
CREATE OR REPLACE VIEW work_references AS
    SELECT project_id,owner_login,conversation_id,run_id,feature_ref,
        CASE WHEN number IS NOT NULL THEN jsonb_build_object('id',run_id,'number',number,'title',title)
            ||CASE WHEN unit IS NULL THEN '{}'::jsonb ELSE jsonb_build_object('unit',unit) END END AS work_ref
    FROM work_labels;
