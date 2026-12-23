-- A change of any size can be reviewed, exported and sent to GitHub.
ALTER TABLE delivery_patches DROP CONSTRAINT IF EXISTS delivery_patches_diff_check;
ALTER TABLE delivery_patches ADD CONSTRAINT delivery_patches_diff_check CHECK (diff<>'');

-- Changed in place, so what a neighbouring migration did to it stays.
DO $$
DECLARE
    body text := pg_get_functiondef('git_handoff(runs,uuid,boolean)'::regprocedure);
    whole text := replace(body,'octet_length(r.diff) NOT BETWEEN 1 AND 2097152','coalesce(r.diff,'''')=''''');
BEGIN
    IF whole=body THEN
        RAISE EXCEPTION 'git_handoff no longer has its size limit where this migration expects it';
    END IF;
    EXECUTE whole;
END $$;

-- Agents can change what a card says.
ALTER TABLE run_record_writes DROP CONSTRAINT run_record_writes_action_check,
    ADD CONSTRAINT run_record_writes_action_check CHECK (action IN ('opened','added','resolved','moved',
        'edited','created','saved','revised','published','proposed','noted','asked','same'));

-- Commands a person always allows in a project, exactly as written. They
-- count for that person's own agents only.
CREATE TABLE allowed_commands (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    login text NOT NULL,
    command text NOT NULL CHECK (command<>''),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id,login,command)
);

-- A research question and its background can be as long as they need.
ALTER TABLE research_runs DROP CONSTRAINT research_runs_question_check,
    DROP CONSTRAINT research_runs_context_check,
    ADD CONSTRAINT research_runs_question_check CHECK (question<>'');

-- A spec of any size can be reviewed.
ALTER TABLE spec_reviews DROP CONSTRAINT spec_reviews_body_check;

-- A project's admins run its maintenance, each with their own lead model
-- and accounts. The project's row names the one who does now.
ALTER TABLE maintenance_lead DROP CONSTRAINT maintenance_lead_pkey,
    DROP CONSTRAINT IF EXISTS maintenance_lead_singleton_check,
    ADD COLUMN login text NOT NULL DEFAULT 'local' PRIMARY KEY;
ALTER TABLE maintenance_projects DROP CONSTRAINT maintenance_projects_login_check;

-- An attempt counts for the project, whoever ran it.
CREATE OR REPLACE VIEW maintenance_status AS
    SELECT i.id,i.project_id,i.repository,i.source,i.number,i.facts,i.checked_at,i.open,
       a.run_id,a.conversation_id,
       CASE
         WHEN NOT i.open THEN 'closed'
         WHEN i.hold IS NOT NULL THEN 'blocked'
         WHEN a.run_id IS NULL THEN 'open'
         WHEN a.item_id<>i.id THEN 'tracked'
         WHEN a.status IN ('queued','running') THEN a.status
         WHEN a.approved AND a.facts=i.facts AND (i.source='alert' OR pr.ready) THEN 'integration'
         ELSE 'blocked'
       END AS state,i.hold,pr.bot_pr
    FROM maintenance_items i
    LEFT JOIN LATERAL (
        SELECT h.item_id,h.facts,h.run_id,r.conversation_id,r.status,
            CASE WHEN r.status='verified' THEN git_handoff(r,i.project_id,true) END AS approved
        FROM maintenance_attempts h JOIN maintenance_items t ON t.id=h.item_id
        JOIN runs r ON r.id=h.run_id JOIN conversations c ON c.id=r.conversation_id
        WHERE h.project_id=i.project_id AND c.project_id=i.project_id
          AND t.repository=i.repository AND t.source=i.source
          AND (i.id=h.item_id OR (i.source='alert' AND maintenance_target(h.facts)=maintenance_target(i.facts)))
        ORDER BY r.created_at DESC,r.id DESC LIMIT 1
    ) a ON true LEFT JOIN maintenance_pr_reviews pr ON pr.run_id=a.run_id;

CREATE OR REPLACE VIEW current_maintenance AS
    SELECT a.run_id,i.project_id,i.repository,a.github_revision,a.facts,a.pulls,
        CASE WHEN e.id IS NOT NULL THEN p.event_pin END AS event_pin,
        e.revision AS event_revision,e.repository_id AS event_repository,
        to_char(e.updated_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS"Z"') AS event_updated
    FROM maintenance_attempts a
    JOIN maintenance_items i ON i.id=a.item_id AND i.project_id=a.project_id
    JOIN maintenance_projects p ON p.project_id=i.project_id AND p.policy=a.policy
    JOIN members m ON m.project_id=p.project_id AND m.login=p.login AND m.role='admin'
    JOIN github_projects g ON g.project_id=i.project_id AND lower(g.repository)=i.repository
    JOIN maintenance_lead l ON l.login=p.login AND l.revision=a.model_revision
    LEFT JOIN maintenance_events e ON e.run_id=a.run_id
    WHERE p.mode IN ('prepare','drive') AND a.github_revision=g.revision AND i.open AND i.facts=a.facts
        AND (e.id IS NULL OR (p.event_revision=e.revision AND (
            (e.source='alert' AND p.event_action IN ('prepare','prepare_and_verify'))
            OR (e.source='pr' AND p.event_action IN ('verify_pr','prepare_and_verify')))
            AND e.project_id=i.project_id AND e.number=i.number AND e.source=i.source
            AND e.repository_id=p.event_repository));

ALTER TABLE maintenance_lead DROP COLUMN singleton;

CREATE FUNCTION revoke_maintenance() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE maintenance_projects SET mode='off',revision=revision+1,policy=gen_random_uuid(),
        checked_at=NULL,alerts=NULL,prs=NULL WHERE project_id=OLD.project_id AND login=OLD.login;
    RETURN NEW;
END $$;
DROP TRIGGER revoke_maintenance ON members;
CREATE TRIGGER revoke_maintenance AFTER UPDATE OF role ON members
    FOR EACH ROW WHEN (NEW.role<>'admin') EXECUTE FUNCTION revoke_maintenance();

-- Another person's new lead model does not touch the server owner's events.
DROP TRIGGER disarm_event_lead ON maintenance_lead;
CREATE TRIGGER disarm_event_lead AFTER UPDATE OF revision ON maintenance_lead
    FOR EACH ROW WHEN (NEW.login='local' AND OLD.revision<>NEW.revision)
    EXECUTE FUNCTION disarm_maintenance_events();

-- What the owner counts: a turn that showed nothing for two hours, whether
-- its processes worked or not, whether it then went on by itself, and a
-- harness that ended before its turn did. `crashes` has the server's own.
ALTER TABLE runs ADD COLUMN quiet text CHECK (quiet IN ('working','stalled')),
    ADD COLUMN went_on boolean NOT NULL DEFAULT false,
    ADD COLUMN died boolean NOT NULL DEFAULT false;
CREATE INDEX recent_runs ON runs(created_at);
