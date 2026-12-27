-- Only a newly agreed mini can start unnamed work. An older delivery,
-- even when waiting, keeps every assignment it had before this upgrade.
ALTER TABLE runs ADD COLUMN temporary_mini boolean NOT NULL DEFAULT false
    CHECK (NOT temporary_mini OR (kind='build' AND parent_run IS NULL));

CREATE INDEX mini_workspaces ON runs(conversation_id) WHERE temporary_mini;

-- Keep the isolated candidate accessible by its result link. Unless it later
-- becomes an interactive chat it is not an entry on the numbered roster.
CREATE FUNCTION agent_history_chat(c conversations) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT c.lane IS NOT NULL OR NOT EXISTS(
        SELECT FROM runs WHERE conversation_id=c.id AND temporary_mini)
$$;

-- The scheduler and agent_work use the same assignment rules. PLN returns
-- for the conclusion, pinned to the originating chat as before.
-- Replace in place so the existing work_activity view keeps the same
-- function reference and sees this rule for a queued DEV launch too.
CREATE OR REPLACE FUNCTION assignment_lane(r runs,e runs,c conversations) RETURNS integer LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN (e.temporary_mini AND r.seat IS DISTINCT FROM 'PLN')
            OR (r.parent_run IS NOT NULL AND r.seat IS NULL)
        THEN NULL ELSE coalesce(r.lane,
          CASE WHEN r.parent_run IS NULL OR r.seat=c.role THEN c.lane END,
          -- Siblings share an assignment, parallel units have their own
          -- envelopes. Continuing a stopped unit keeps its previous seats.
          (SELECT s.lane FROM runs s WHERE s.parent_run=r.parent_run AND s.seat=r.seat
              AND s.lane IS NOT NULL ORDER BY s.created_at DESC,s.id DESC LIMIT 1),
          CASE WHEN e.sprint_item IS NOT NULL THEN (
            SELECT s.lane FROM runs earlier JOIN runs s ON s.parent_run=earlier.id
            WHERE earlier.conversation_id=c.id AND earlier.sprint_item=e.sprint_item
              AND s.seat=r.seat AND s.lane IS NOT NULL
            ORDER BY s.created_at DESC,s.id DESC LIMIT 1) END,
          CASE WHEN r.seat='PLN' THEN e.planner_lane END,
          -- An agreed launch belongs to the actual agent that proposed it.
          (SELECT coalesce(origin.lane,source.lane) FROM launch_proposals p
            JOIN runs origin ON origin.id=p.run_id JOIN conversations source ON source.id=origin.conversation_id
            WHERE p.launched_run=e.id AND source.role=r.seat AND source.project_id=c.project_id
              AND source.owner_login=c.owner_login LIMIT 1)
        ) END
$$;

-- A subagent belongs to its originating numbered shell, even across a
-- handoff to a temporary worker or a research run outliving its chat turn.
-- A role with a single unnumbered seat has the same scope as its first lane.
CREATE FUNCTION subagent_shell(work uuid) RETURNS text
LANGUAGE sql STABLE STRICT AS $$
    SELECT CASE WHEN e.temporary_mini
        THEN coalesce(origin.role,c.role) || ':' || coalesce(source.lane,origin.lane,c.lane,1)
        ELSE coalesce(active.seat,c.role) || ':' || coalesce(active.lane,e.lane,c.lane,1) END
    FROM runs e JOIN conversations c ON e.conversation_id=c.id
    LEFT JOIN launch_proposals p ON p.launched_run=e.id
    LEFT JOIN runs source ON source.id=p.run_id
    LEFT JOIN conversations origin ON origin.id=source.conversation_id
    LEFT JOIN runs active ON active.parent_run=e.id AND active.status='running'
    WHERE e.id=work
$$;

-- A step may prepare a checkout, await a person or run host checks without
-- executing a model. Count only the model invocation of a temporary worker.
ALTER TABLE runs ADD COLUMN subagent_live boolean NOT NULL DEFAULT false;
ALTER TABLE research_runs ADD COLUMN subagent_live boolean NOT NULL DEFAULT false,
    ADD COLUMN subagent_origin text, ADD COLUMN subagent_choice jsonb;
UPDATE research_runs SET subagent_origin=subagent_shell(parent_run_id)
    WHERE parent_run_id IS NOT NULL AND status IN ('queued','running');

CREATE FUNCTION reset_subagent() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.subagent_live := false;
    RETURN NEW;
END $$;
CREATE TRIGGER reset_subagent BEFORE UPDATE OF status ON runs
    FOR EACH ROW WHEN (OLD.subagent_live AND NEW.status<>'running')
    EXECUTE FUNCTION reset_subagent();
CREATE TRIGGER reset_subagent BEFORE UPDATE OF status ON research_runs
    FOR EACH ROW WHEN (OLD.subagent_live AND NEW.status<>'running')
    EXECUTE FUNCTION reset_subagent();

-- A host-controlled assignment may have no saved presets. Only the tool
-- receipts live here, never the assignment, prompts or answers.
ALTER TABLE runs DROP CONSTRAINT runs_mixed_helpers,
    ADD CONSTRAINT runs_mixed_helpers CHECK (mixed_helpers IS NULL OR
        jsonb_array_length(mixed_helpers->'choices') BETWEEN 0 AND 3);

CREATE FUNCTION stop_subagents(data jsonb) RETURNS jsonb
LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT jsonb_set(data,'{calls}',(
            SELECT coalesce(jsonb_agg(CASE WHEN call->>'status' IN ('queued','running')
                THEN call || jsonb_build_object('status','cancelled',
                    'reason','The turn stopped before the subagent finished.')
                ELSE call END ORDER BY n),'[]')
            FROM jsonb_array_elements(data->'calls') WITH ORDINALITY c(call,n)))
$$;
CREATE OR REPLACE FUNCTION close_consultation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT NEW.input_open OR NEW.cancel_requested OR NEW.status<>'running' THEN
        NEW.mixed_helpers := stop_subagents(NEW.mixed_helpers);
    END IF;
    RETURN NEW;
END $$;

-- Only active work enters this projection. Consumers join through the
-- authorized work, never directly from a login, project label or transcript.
CREATE INDEX subagent_steps ON runs(parent_run)
    WHERE parent_run IS NOT NULL AND status IN ('queued','running');
CREATE INDEX subagent_calls ON runs(id)
    WHERE status='running' AND mixed_helpers IS NOT NULL;
CREATE INDEX subagent_research ON research_runs(parent_run_id)
    WHERE status IN ('queued','running') AND parent_run_id IS NOT NULL;
CREATE VIEW subagent_activity AS
    SELECT work_id, (count(*) FILTER (WHERE executing))::int AS running,
           count(*)::int AS outstanding
    FROM (
        SELECT e.id AS work_id, s.subagent_live AND NOT EXISTS (
            SELECT FROM pending_questions q WHERE q.run_id=e.id) AS executing
        FROM runs s JOIN runs e ON e.id=s.parent_run
        WHERE s.parent_run IS NOT NULL AND s.status IN ('queued','running')
          AND s.step IN ('develop','repair','review','verify','liberties')
          AND e.temporary_mini
        UNION ALL
        SELECT r.id, receipt->>'status'='running'
        FROM runs r CROSS JOIN LATERAL jsonb_array_elements(r.mixed_helpers->'calls') c(receipt)
        WHERE r.status='running' AND r.mixed_helpers IS NOT NULL
          AND receipt->>'status' IN ('queued','running')
        UNION ALL
        SELECT x.parent_run_id, x.subagent_live
        FROM research_runs x
        WHERE x.status IN ('queued','running') AND x.parent_run_id IS NOT NULL
    ) workers GROUP BY work_id;
