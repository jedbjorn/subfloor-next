-- Decisions learn when to ask (src/decisions.rs). A shell submits a decision
-- the person made, with their words. TypeSafe's Jev scores it when the owner
-- turned that on, and the host decides: note it, ask for one tap, or keep it
-- as a hint. How each one ended is what the host learns from.

-- The stream a decision belongs to, when it was filed under one. Without
-- one, the features that link it still say.
ALTER TABLE decisions ADD COLUMN stream_id uuid REFERENCES streams ON DELETE SET NULL;

CREATE TABLE decision_submissions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    -- The person whose decision it is, never the shell.
    login text NOT NULL REFERENCES operators,
    run_id uuid REFERENCES runs ON DELETE SET NULL,
    body text NOT NULL,
    -- Their own words, found in the chat, and which message held them.
    words text,
    said_in text,
    CHECK ((words IS NULL) = (said_in IS NULL)),
    -- The decision it became. A hint has none, and neither has a repeat of
    -- one on record: refers_to names that one, or the one it replaces.
    decision_id uuid UNIQUE REFERENCES decisions ON DELETE SET NULL,
    relation text NOT NULL CHECK (relation IN ('new','same','replaces')),
    refers_to uuid REFERENCES decisions ON DELETE SET NULL,
    stream_id uuid REFERENCES streams ON DELETE SET NULL,
    -- What the model answered. Without an answer, why there is none.
    model text,
    lasting double precision CHECK (lasting BETWEEN 0 AND 1),
    score double precision CHECK (score BETWEEN 0 AND 1),
    answers jsonb,
    unjudged text CHECK (unjudged IN ('off','unquoted','no_key','rejected','secret','limited','timeout','unavailable')),
    CHECK ((score IS NULL) = (model IS NULL) AND (score IS NULL) = (lasting IS NULL)),
    outcome text NOT NULL CHECK (outcome IN ('noted','asked','hint','same')),
    -- The same text as one on record needs no model.
    CHECK (outcome = 'same' OR (unjudged IS NULL) = (score IS NOT NULL)),
    -- Null while it waits, and for hints and repeats. 'overtaken': another
    -- decision took its place before the person answered.
    ended text CHECK (ended IN ('accepted','reworded','moved','refused','noted','undone','overtaken')),
    ended_at timestamptz,
    ended_by text REFERENCES operators,
    -- What publishing it changed elsewhere, so Undo puts it back.
    undo jsonb,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX decision_submissions_person ON decision_submissions(project_id,login,created_at DESC);

-- What a decision's card and receipt show about how it got there. The text
-- comes along only while it waits for a tap, and the quote, from a private
-- chat, only for the person who wrote it.
CREATE FUNCTION decision_submission_item(decision uuid, reader text) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_strip_nulls(jsonb_build_object('status',d.status,'outcome',s.outcome,'ended',s.ended,
        'words',CASE WHEN s.login=reader THEN s.words END,'unjudged',s.unjudged,
        'lasting',round(s.lasting::numeric*100)::int,'score',round(s.score::numeric*100)::int,
        'waiting',CASE WHEN s.outcome='asked' AND d.status='proposed' THEN true END,
        'can_undo',CASE WHEN s.outcome='noted' AND d.status='active' THEN true END,
        'body',CASE WHEN d.status='proposed' THEN d.body END,
        'stream',(SELECT t.name FROM streams t WHERE t.id=d.stream_id),
        'replaces',(SELECT jsonb_build_object('id',p.id,'number',n.number,'title',decision_title(p.body))
            FROM decisions p JOIN decision_numbers n ON n.decision_id=p.id WHERE p.id=d.supersedes)))
    FROM decision_submissions s JOIN decisions d ON d.id=s.decision_id WHERE d.id=decision
$$;

-- One tap for the person whose shell submitted it, while they are an admin.
-- A member's submission is a proposal and waits for an admin as before.
CREATE VIEW waiting_decisions AS
    SELECT d.id,s.login,s.project_id,s.run_id,s.created_at
    FROM decision_submissions s JOIN decisions d ON d.id=s.decision_id AND d.status='proposed'
    JOIN members m ON m.project_id=s.project_id AND m.login=s.login AND m.role='admin'
    WHERE s.outcome='asked';

ALTER TABLE run_record_writes DROP CONSTRAINT run_record_writes_action_check,
    ADD CONSTRAINT run_record_writes_action_check CHECK (action IN ('opened','added','resolved','moved',
        'created','saved','revised','published','proposed','noted','asked','same'));

-- Off until the owner turns it on: project text goes to TypeSafe.
CREATE TABLE decision_settings (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    jev boolean NOT NULL DEFAULT false
);
INSERT INTO decision_settings DEFAULT VALUES;

-- TypeSafe's key: integrated and global only, like the search clients.
ALTER TABLE vault_entries DROP CONSTRAINT vault_entries_kind_check,
    ADD CONSTRAINT vault_entries_kind_check CHECK (kind IN ('openai','anthropic','deepseek',
        'ollama-cloud','openai-compatible','github','cloudflare','custom','brave','tavily','typesafe'));
ALTER TABLE vault_entries DROP CONSTRAINT vault_entries_check1,
    ADD CONSTRAINT vault_entries_check1 CHECK (kind IN ('openai','anthropic','deepseek',
        'ollama-cloud','openai-compatible','github','brave','tavily','typesafe')
        OR (hint IS NULL AND previous_hint IS NULL));
ALTER TABLE vault_entries ADD CONSTRAINT vault_entries_typesafe_global
    CHECK (kind <> 'typesafe' OR project_id IS NULL);
