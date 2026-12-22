-- A role's proposal to start work (src/launch.rs): the values the launch
-- form opens with, already checked by the host. One per turn. A proposal
-- starts nothing. The person's own launch request does, and records here
-- which run came of it, so one proposal starts work at most once.
CREATE TABLE launch_proposals (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    proposal jsonb NOT NULL,
    launched_run uuid REFERENCES runs ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX launch_proposal_result ON launch_proposals(launched_run) WHERE launched_run IS NOT NULL;

-- The "Launch form now" line a turn's prompt carried. A turn that resumes a
-- native session is told again only when the line changed.
CREATE TABLE launch_lines (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    digest text NOT NULL
);

-- What a chat shows on the turn that proposed: the proposal, the run the
-- person started from it, and whether a later turn of the chat proposed again.
CREATE FUNCTION launch_proposal_item(turn uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT p.proposal || jsonb_build_object(
        'launched',(SELECT jsonb_build_object('id',l.id,'conversation_id',l.conversation_id,'kind',l.kind)
                    FROM runs l WHERE l.id=p.launched_run),
        'replaced',EXISTS(
            SELECT FROM launch_proposals n JOIN runs later ON later.id=n.run_id
            WHERE later.conversation_id=r.conversation_id AND (later.created_at,later.id)>(r.created_at,r.id)))
    FROM launch_proposals p JOIN runs r ON r.id=p.run_id WHERE p.run_id=turn
$$;
