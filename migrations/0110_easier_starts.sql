-- A saved preset may have several fallbacks in order, from any provider,
-- OpenCode included. What is saved stays as it is.
ALTER TABLE model_presets
    DROP CONSTRAINT IF EXISTS model_presets_fallback_check,
    DROP CONSTRAINT model_presets_provider_check,
    ADD CONSTRAINT model_presets_provider_check CHECK (
        provider IN ('codex','claude') OR (provider='opencode' AND model IS NOT NULL)
    );

-- Any project role may offer to take the work to another.
ALTER TABLE handoff_offers
    DROP CONSTRAINT handoff_offers_role_check,
    ADD CONSTRAINT handoff_offers_role_check CHECK (role IN ('PLN','DEV','REV','ADM'));

-- Some projects publish or deploy when their default branch changes. An admin
-- says whether, and where it does a sprint merges only on the person's own
-- word. Null: nobody said yet, so merges wait and the person is asked once.
ALTER TABLE projects ADD COLUMN merge_deploys boolean;
-- A sprint or mini-sprint whose merges wait for that answer.
ALTER TABLE runs ADD COLUMN merge_asks boolean NOT NULL DEFAULT false;
CREATE INDEX runs_merge_asks ON runs(conversation_id) WHERE merge_asks;

-- Another role passed this on to a turn: the person did not write it.
ALTER TABLE run_inputs ADD COLUMN passed_on boolean NOT NULL DEFAULT false;
ALTER TABLE run_questions ADD COLUMN passed_on boolean NOT NULL DEFAULT false;

-- A form an agent filled in waits in Check in until the person looks at it.
ALTER TABLE launch_proposals ADD COLUMN seen_at timestamptz;
UPDATE launch_proposals SET seen_at=created_at;
CREATE VIEW waiting_launches AS
    SELECT p.run_id,p.created_at,p.proposal,c.id AS conversation_id,c.project_id,c.role,c.owner_login AS login
    FROM launch_proposals p JOIN runs r ON r.id=p.run_id JOIN conversations c ON c.id=r.conversation_id
    JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE p.launched_run IS NULL AND p.seen_at IS NULL
      AND NOT EXISTS (SELECT FROM launch_proposals n JOIN runs later ON later.id=n.run_id
          WHERE later.conversation_id=r.conversation_id AND (later.created_at,later.id)>(r.created_at,r.id));

-- As in 0078, and for work that started: what it is called, which models run
-- it and whether it still can be stopped.
CREATE OR REPLACE FUNCTION launch_proposal_item(turn uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT p.proposal || jsonb_build_object(
        'launched',(SELECT jsonb_build_object('id',l.id,'conversation_id',l.conversation_id,'kind',l.kind,
                'number',w.number,'label',w.label,'status',l.status,'stopping',l.cancel_requested,
                'seats',(SELECT jsonb_agg(jsonb_build_object('role',s.role,'provider',s.lead->>'provider',
                        'model',s.lead->>'model','effort',s.lead->>'effort') ORDER BY s.place)
                    FROM (VALUES (1,'DEV',coalesce(l.delivery#>'{rounds,-1,developer}',
                                jsonb_build_object('provider',l.provider,'model',l.model,'effort',l.effort))),
                            (2,'REV',l.delivery->'reviewer'),(3,'PLN',nullif(l.delivery->'planner','null'))) s(place,role,lead)
                    WHERE s.lead IS NOT NULL))
            FROM runs l LEFT JOIN work_labels w ON w.run_id=l.id WHERE l.id=p.launched_run),
        'seen',p.seen_at IS NOT NULL,
        'replaced',EXISTS(
            SELECT FROM launch_proposals n JOIN runs later ON later.id=n.run_id
            WHERE later.conversation_id=r.conversation_id AND (later.created_at,later.id)>(r.created_at,r.id)))
    FROM launch_proposals p JOIN runs r ON r.id=p.run_id WHERE p.run_id=turn
$$;
