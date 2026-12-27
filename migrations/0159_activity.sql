-- Only durable deliveries have unread state. An upgrade has no evidence
-- about what the person already saw, so it leaves old transcripts alone.
-- The receipt ID distinguishes two saves of the same spec on the same turn.
CREATE TABLE unseen_results (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    owner_login text NOT NULL,
    project_id uuid NOT NULL,
    conversation_id uuid NOT NULL REFERENCES conversations ON DELETE CASCADE,
    run_id uuid NOT NULL REFERENCES runs ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('spec','file','work')),
    source_id uuid NOT NULL,
    receipt bigint REFERENCES run_record_writes ON DELETE CASCADE,
    role text NOT NULL,
    lane integer,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    FOREIGN KEY (project_id,owner_login) REFERENCES members ON DELETE CASCADE,
    CHECK ((kind='spec')=(receipt IS NOT NULL))
);
CREATE INDEX private_results ON unseen_results(owner_login,project_id,created_at DESC);
CREATE INDEX chat_results ON unseen_results(conversation_id,run_id);
CREATE UNIQUE INDEX one_delivery ON unseen_results(run_id,kind,source_id) WHERE receipt IS NULL;
CREATE UNIQUE INDEX one_receipt ON unseen_results(receipt) WHERE receipt IS NOT NULL;

CREATE FUNCTION deliver_result() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    turn uuid;
    source uuid;
    writing bigint;
    writer text;
BEGIN
    IF TG_ARGV[0]='file' THEN
        turn:=NEW.run_id;
        source:=NEW.id;
    ELSIF TG_ARGV[0]='spec' THEN
        IF NOT EXISTS(SELECT FROM documents d WHERE d.id=NEW.item_id AND d.project_id=NEW.project_id
                      AND d.kind='spec') THEN RETURN NULL; END IF;
        turn:=NEW.run_id;
        source:=NEW.item_id;
        writing:=NEW.id;
        writer:=NEW.role;
    ELSE
        IF TG_OP='UPDATE' AND OLD.status IN ('complete','verified') THEN RETURN NULL; END IF;
        turn:=NEW.id;
        source:=NEW.id;
    END IF;
    INSERT INTO unseen_results(owner_login,project_id,conversation_id,run_id,kind,source_id,receipt,role,lane)
    SELECT c.owner_login,c.project_id,c.id,r.id,TG_ARGV[0],source,writing,coalesce(writer,c.role),
           CASE WHEN writer IS NULL OR writer=c.role THEN coalesce(r.lane,c.lane)
                ELSE (SELECT s.lane FROM runs s WHERE s.parent_run=r.id AND s.status='running'
                       AND s.seat=writer AND s.lane IS NOT NULL LIMIT 1) END
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE r.id=turn AND c.role<>'OPS'
    ON CONFLICT DO NOTHING;
    RETURN NULL;
END $$;

-- Driver evidence, checks, uploads, Ask replies and command exits are not
-- file deliveries or finished work. A conducted step has no chat of its own.
CREATE TRIGGER result_file AFTER INSERT ON outputs FOR EACH ROW
    WHEN (NEW.bytes IS NOT NULL AND NEW.drive_round IS NULL AND NEW.acceptance_id IS NULL)
    EXECUTE FUNCTION deliver_result('file');
CREATE TRIGGER result_spec AFTER INSERT ON run_record_writes FOR EACH ROW
    WHEN (NEW.kind='document' AND NEW.action IN ('saved','revised'))
    EXECUTE FUNCTION deliver_result('spec');
CREATE TRIGGER result_work AFTER INSERT OR UPDATE OF status ON runs FOR EACH ROW
    WHEN (NEW.kind IN ('build','sprint') AND NEW.status IN ('complete','verified')
          AND NOT NEW.cancel_requested AND NEW.job_parent IS NULL)
    EXECUTE FUNCTION deliver_result('work');

-- The same required actions keep the exact chat open and take precedence on
-- its agent. A deleted chat leaves a question only on its project. Check in
-- continues to own the dismissal and replacement rules for stopped prompts.
CREATE INDEX outstanding_launches ON launch_proposals(run_id) WHERE launched_run IS NULL AND seen_at IS NULL;
CREATE INDEX outstanding_cards ON delivery_cards(run_id) WHERE state='asked';
CREATE INDEX outstanding_decisions ON decision_submissions(login,project_id) WHERE outcome='asked';
CREATE INDEX held_for_person ON runs(conversation_id)
    WHERE status='blocked' AND reserve_held AND NOT cancel_requested;

CREATE VIEW chat_actions AS
    SELECT owner_login,project_id,conversation_id,run_id,role,'question'::text AS detail,
           id AS source_id,created_at
    FROM waiting_questions WHERE project_id IS NOT NULL AND role<>'OPS'
    UNION ALL
    SELECT q.owner_login,q.project_id,q.conversation_id,q.run_id,l.role,'command',l.id,l.created_at
    FROM pending_questions q JOIN run_questions l ON l.id=q.id WHERE l.role<>'OPS'
    UNION ALL
    SELECT i.owner_login,i.project_id,i.conversation_id,i.id,i.role,'question',i.id,i.updated_at
    FROM check_in i WHERE i.question IS NOT NULL AND i.role<>'OPS'
    UNION ALL
    SELECT c.owner_login,c.project_id,c.id,r.id,c.role,'reserve',r.id,r.created_at
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status='blocked' AND r.reserve_held AND NOT r.cancel_requested AND r.question IS NULL
      AND NOT EXISTS(SELECT FROM runs n WHERE n.conversation_id=c.id AND (n.created_at,n.id)>(r.created_at,r.id))
    UNION ALL
    SELECT login,project_id,conversation_id,run_id,role,'launch',run_id,created_at FROM waiting_launches
    UNION ALL
    SELECT k.login,k.project_id,k.conversation_id,k.run_id,c.role,'card',k.run_id,k.created_at
    FROM waiting_cards k JOIN conversations c ON c.id=k.conversation_id
    UNION ALL
    SELECT d.login,d.project_id,c.id,d.run_id,c.role,'decision',d.id,d.created_at
    FROM waiting_decisions d JOIN runs r ON r.id=d.run_id JOIN conversations c ON c.id=r.conversation_id
    WHERE c.owner_login=d.login AND c.project_id=d.project_id
    UNION ALL
    -- Only this person's own approvals here, even for an administrator.
    SELECT c.owner_login,c.project_id,c.id,r.id,c.role,
           CASE WHEN p.merge_wait IN ('approval','blocked','overlaps','answered')
                THEN 'merge_'||p.merge_wait ELSE 'merge' END,r.id,p.updated_at
    FROM pull_requests p JOIN runs r ON r.id=p.run_id JOIN conversations c ON c.id=r.conversation_id
    LEFT JOIN work_items u ON u.unit_run=r.id
    WHERE p.state='open' AND p.project_id=c.project_id AND NOT EXISTS(SELECT FROM merges x WHERE x.pull_request=p.id)
      AND (p.merge_wait IN ('approval','blocked')
        OR (p.merge_wait IN ('overlaps','answered') AND NOT EXISTS(SELECT FROM merge_word(p) g WHERE g.pr_id=p.id))
        OR (((r.status='running' AND NOT r.cancel_requested AND r.delivery->>'stage'='merging')
            OR (r.status='verified' AND EXISTS(SELECT FROM runs s WHERE s.id=u.run_id
                AND s.status IN ('running','blocked') AND NOT s.cancel_requested)))
            AND NOT EXISTS(SELECT FROM merge_word(p))));

-- Assignments, not the roster, selected chat, or a proposed participant.
-- A conducted envelope is not a second worker. While it has no active step
-- it can still be paused (limits or a hold between stages). An unassigned
-- step still describes activity in the project and its original chat.
CREATE VIEW work_activity AS
    SELECT c.owner_login,c.project_id,c.id AS conversation_id,e.id AS run_id,
           CASE WHEN r.parent_run IS NULL THEN c.role ELSE r.seat END AS role,
           CASE WHEN r.status='running' THEN r.lane ELSE assignment_lane(r,e,c) END AS lane,
           CASE WHEN r.status='blocked' OR (r.status='queued' AND work_on_hold(e))
                THEN 'paused' ELSE r.status END AS state,
           CASE WHEN e.sprint_run IS NOT NULL THEN 'sprint'
                WHEN e.kind='build' AND e.delivery->>'agreed'='true' THEN 'mini' ELSE e.kind END AS kind,
           r.step AS stage,e.created_at,r.id AS source_id
    FROM runs r JOIN runs e ON e.id=coalesce(r.parent_run,r.id)
    JOIN conversations c ON c.id=e.conversation_id
    WHERE c.role<>'OPS' AND NOT r.conducted
      AND (r.status IN ('queued','running') OR (r.status='blocked' AND r.resume_at IS NOT NULL))
      AND (r.status='running' OR NOT r.cancel_requested)
    UNION ALL
    SELECT c.owner_login,c.project_id,c.id,e.id,
           CASE WHEN e.status='blocked' THEN coalesce(s.seat,c.role) END,
           CASE WHEN e.status='blocked' THEN coalesce(s.lane,e.lane,c.lane) END,
           CASE WHEN e.status='blocked' OR work_on_hold(e) THEN 'paused' ELSE 'queued' END,
           CASE WHEN e.sprint_run IS NOT NULL THEN 'sprint'
                WHEN e.kind='build' AND e.delivery->>'agreed'='true' THEN 'mini' ELSE e.kind END,
           CASE WHEN e.status='blocked' THEN s.step END,e.created_at,e.id
    FROM runs e JOIN conversations c ON c.id=e.conversation_id
    LEFT JOIN LATERAL (SELECT seat,lane,step FROM runs WHERE parent_run=e.id
                       ORDER BY created_at DESC,id DESC LIMIT 1) s ON true
    WHERE e.conducted AND c.role<>'OPS' AND NOT e.cancel_requested
      -- A running parent waiting on parallel units, a merge, or its next
      -- step is not itself queued. Keep genuine launch waits and holds.
      AND (e.status='queued' OR (e.status='running' AND work_on_hold(e))
          OR (e.status='blocked' AND e.resume_at IS NOT NULL))
      AND NOT EXISTS(SELECT FROM runs child WHERE child.parent_run=e.id AND
          (child.status IN ('queued','running') OR (child.status='blocked' AND child.resume_at IS NOT NULL)));
