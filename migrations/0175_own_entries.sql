-- Decisions and preferences belong to one person and are in force when filed
-- (src/decisions.rs). An entry is a row of `decisions` or of `preferences`;
-- the view `entries` reads both in one shape. Nothing here depends on this
-- file's number.

-- Approval, feedback and the quote go. Nothing waits for an answer any more.
CREATE OR REPLACE VIEW chat_actions AS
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
DROP VIEW waiting_decisions;
DROP FUNCTION decision_submission_item(uuid,text);
DROP FUNCTION decision_submission_base(uuid,text);
DROP FUNCTION decision_review(uuid);
DROP FUNCTION current_review(uuid,jsonb);
DROP TABLE decision_consolidations;
DROP TABLE decision_submissions;

-- The lines under earlier replies read as the new ones do. Every preference
-- from before holds in all of that person's projects.
UPDATE run_record_writes SET action='noted',title='Decision recorded' WHERE kind='decision';
UPDATE run_record_writes SET title='Global preference recorded' WHERE kind='preference';

-- The codes of the log (`entry_log`, below) are types of their own, so that
-- none of its columns can hold a line or a message. A reason is also what a
-- long record keeps when a pass left it as it is.
CREATE TYPE entry_action AS ENUM
    ('reworded','combined','replaced','repeat','widened','placed','related','distilled','left','mark');
CREATE TYPE entry_event AS ENUM
    ('judged','action','refused','undone','edited','moved','retired','mark_lifted','related_added','related_removed',
     'again');
CREATE TYPE entry_reason AS ENUM
    ('off','no_key','rejected','secret','limited','timeout','unavailable','invalid','too_large',
     'no_fit','separate','too_many','too_long','failed_twice','changed','interrupted','undone');
CREATE TYPE entry_question AS ENUM
    ('captures','invents','complete','standing','withdrawn','later','project','impact',
     'same','breaks','left','adds','kept','stale','feature','stream','again');

-- Long: more than one line, or more than 280 characters. The one test.
CREATE FUNCTION entry_long(body text) RETURNS boolean LANGUAGE sql IMMUTABLE AS $$
    SELECT char_length(body)>280 OR body ~ '[\n\r]'
$$;

-- The owner of a decision is who accepted it, else who wrote it: no row is
-- rewritten for that, and an import that is accepted becomes the accepter's.
-- `memory` is one line of at most 280 characters, as chat files it and the
-- engine writes it. The rest are the records from before and those written
-- through the API or imported. A long one is in force as it is until the
-- engine has distilled it into lines, which take its place.
-- A decision belongs to one stream (`stream_id`), or with none to the whole
-- project.
ALTER TABLE decisions
    DROP COLUMN deferred,
    -- The feature it was made on: where it came from, for the receipt and
    -- the evidence. It decides nothing.
    ADD COLUMN made_on uuid REFERENCES features ON DELETE SET NULL,
    -- One case or taken back. Later stays in `later`; an entry has one mark.
    ADD COLUMN read_as text CHECK (read_as IN ('one_case','taken_back')),
    ADD CONSTRAINT one_mark CHECK (NOT later OR read_as IS NULL),
    -- The person wrote this text or restored it, so the engine leaves it.
    ADD COLUMN by_hand boolean NOT NULL DEFAULT false,
    -- Counts every change to the entry or its related streams.
    ADD COLUMN revision integer NOT NULL DEFAULT 1,
    -- Why it is out of force, and the entry that took its place, of either kind.
    ADD COLUMN retired_why text CHECK (retired_why IN
        ('edited','retired','reworded','combined','replaced','repeat','distilled','limit','now_global','undone')),
    ADD COLUMN replaced_by uuid,
    ADD COLUMN retired_at timestamptz,
    -- A long record in force and its pass. `waits`: it has not had it, and
    -- the engine may take it from `distil_from`. `rests`: a pass left it as
    -- it is for the reason in `distil_why`, or its owner undid one; it stays
    -- so until the owner asks again or edits it. This is a state of the
    -- record, not a job: with Jev off nothing is asked and nothing fails.
    ADD COLUMN distil text CHECK (distil IN ('waits','rests')),
    ADD COLUMN distil_from timestamptz,
    ADD COLUMN distil_why entry_reason,
    ADD CONSTRAINT distil_state CHECK ((distil IS NOT DISTINCT FROM 'waits')=(distil_from IS NOT NULL)
        AND (distil_why IS NULL OR distil IS NOT DISTINCT FROM 'rests')),
    -- The record a line was distilled from. It is the line's evidence, and
    -- the record reads "distilled into" the lines that name it.
    ADD COLUMN distilled_from uuid REFERENCES decisions,
    -- No score yet: it counts as 0.5 when a list makes room.
    ALTER COLUMN impact DROP NOT NULL,
    ALTER COLUMN impact DROP DEFAULT;
CREATE INDEX distilled_lines ON decisions(distilled_from) WHERE distilled_from IS NOT NULL;
UPDATE decisions SET body=btrim(regexp_replace(body,'[\n\r]+',' ','g')) WHERE memory AND body ~ '[\n\r]';
ALTER TABLE decisions ADD CONSTRAINT one_line CHECK (NOT memory OR body !~ '[\n\r]');
-- A longer record in force was never scored: the 0 it holds was a default.
UPDATE decisions SET impact=NULL WHERE NOT memory AND status='active';

-- What replaced an entry that left before this, where the records say.
UPDATE decisions old SET replaced_by=r.decision_id
FROM decision_replaces r JOIN decisions newer ON newer.id=r.decision_id AND newer.status IN ('active','superseded')
WHERE old.id=r.replaces AND old.status='superseded';

-- A proposal that did not come from a v1 import is in force for its author.
-- What approval would have retired stays beside it: one from chat is queued
-- below and judged like a new filing. One that was to replace a decision no
-- longer in force could not be accepted before, and is not in force now.
CREATE TEMP TABLE put_in_force ON COMMIT DROP AS
    SELECT d.id,d.project_id,d.memory,d.created_at FROM decisions d
    WHERE d.status='proposed'
      AND NOT EXISTS(SELECT FROM legacy_items l WHERE l.kind='decision' AND l.id=d.id)
      AND (d.supersedes IS NULL OR EXISTS(SELECT FROM decisions o WHERE o.id=d.supersedes AND o.status='active'));
UPDATE decisions d SET status='obsolete' WHERE d.status='proposed'
    AND NOT EXISTS(SELECT FROM legacy_items l WHERE l.kind='decision' AND l.id=d.id)
    AND NOT EXISTS(SELECT FROM put_in_force p WHERE p.id=d.id);
-- A longer record goes on the cards its author chose. A line has a stream
-- and is on no card: saving a card accepts only the lines made for it.
WITH linked AS (
    INSERT INTO feature_decisions(feature_id,decision_id)
    SELECT l.feature_id,l.decision_id FROM decision_links l JOIN put_in_force p ON p.id=l.decision_id
    WHERE l.linked AND NOT p.memory
    ON CONFLICT DO NOTHING RETURNING feature_id
), unlinked AS (
    DELETE FROM feature_decisions fd USING decisions d WHERE d.id=fd.decision_id AND d.memory
    RETURNING fd.feature_id
), changed AS (
    UPDATE features SET revision=revision+1,updated_at=now()
    WHERE id IN (SELECT feature_id FROM linked UNION SELECT feature_id FROM unlinked)
    RETURNING project_id
)
UPDATE projects SET plan_revision=plan_revision+1 WHERE id IN (SELECT project_id FROM changed);
-- A line that held for one feature holds for that feature's stream. The
-- feature stays on it as where it was made.
UPDATE decisions d SET made_on=d.memory_feature,memory_feature=NULL,
    stream_id=coalesce(d.stream_id,(SELECT f.stream_id FROM features f WHERE f.id=d.memory_feature))
WHERE d.memory_feature IS NOT NULL;
DELETE FROM decision_links WHERE decision_id IN (SELECT id FROM put_in_force);
DELETE FROM decision_retires WHERE decision_id IN (SELECT id FROM put_in_force);
UPDATE decisions SET status='active',supersedes=NULL,revision=revision+1,
    impact=CASE WHEN memory THEN impact END WHERE id IN (SELECT id FROM put_in_force);
-- Every long decision in force is unchanged and has not had its pass.
UPDATE decisions SET distil='waits',distil_from=now() WHERE status='active' AND entry_long(body);
CREATE INDEX long_records ON decisions((coalesce(accepted_by,author)),project_id,created_at)
    WHERE status='active' AND distil='waits';

-- A preference belongs to one project, or with no project to all of that
-- person's projects. Each one from before this holds everywhere, as it did.
ALTER TABLE preferences
    ADD COLUMN project_id uuid REFERENCES projects ON DELETE CASCADE,
    ADD COLUMN mark text CHECK (mark IN ('later','one_case','taken_back')),
    ADD COLUMN by_hand boolean NOT NULL DEFAULT false,
    ADD COLUMN revision integer NOT NULL DEFAULT 1,
    ADD COLUMN retired_why text CHECK (retired_why IN
        ('edited','retired','reworded','combined','replaced','repeat','limit','now_global','undone')),
    ADD COLUMN replaced_by uuid,
    ADD COLUMN retired_at timestamptz,
    ALTER COLUMN impact DROP NOT NULL;
UPDATE preferences SET body=btrim(regexp_replace(body,'[\n\r]+',' ','g')) WHERE body ~ '[\n\r]';
ALTER TABLE preferences ADD CONSTRAINT one_line CHECK (body !~ '[\n\r]');
DROP INDEX personal_memory;
CREATE INDEX personal_memory ON preferences(login,project_id) WHERE active;
CREATE INDEX own_decisions ON decisions((coalesce(accepted_by,author)),project_id) WHERE status='active';

-- A list is read by its stream, no longer by a feature.
DROP INDEX current_memory;
CREATE INDEX current_memory ON decisions(project_id,stream_id,impact) WHERE status='active';

-- The streams a decision holds for beside its own, each with Jev's score
-- and who set it. One that was removed stays, so nothing sets it again.
CREATE TABLE decision_related (
    decision_id uuid REFERENCES decisions ON DELETE CASCADE,
    stream_id uuid REFERENCES streams ON DELETE CASCADE,
    score double precision CHECK (score BETWEEN 0 AND 1),
    set_by text NOT NULL CHECK (set_by IN ('engine','person')),
    removed_by text CHECK (removed_by IN ('engine','person')),
    changed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (decision_id,stream_id)
);
CREATE INDEX related_decisions ON decision_related(stream_id) WHERE removed_by IS NULL;

-- Both kinds in one shape. A global decision cannot be stored: a decision's
-- project is required, and only a preference can be without one. A stream,
-- related streams and the feature it was made on exist for decisions only.
CREATE VIEW entries AS
    SELECT d.id,'decision'::text AS kind,coalesce(d.accepted_by,d.author) AS owner,d.project_id,
           d.stream_id,d.made_on,d.body,CASE WHEN d.later THEN 'later' ELSE d.read_as END AS mark,
           d.by_hand,d.memory AS line,d.status='active' AS current,d.status,d.impact,d.sources,d.revision,
           d.retired_why,d.replaced_by,d.retired_at,d.created_at,d.distil,d.distil_why,d.distilled_from
    FROM decisions d
    UNION ALL
    SELECT p.id,'preference',p.login,p.project_id,NULL,NULL,p.body,p.mark,p.by_hand,true,p.active,
           CASE WHEN p.active THEN 'active' ELSE 'retired' END,p.impact,p.sources,p.revision,
           p.retired_why,p.replaced_by,p.retired_at,p.created_at,NULL,NULL,NULL
    FROM preferences p;

-- Who reads an entry: its owner, and for the line of a decision every member
-- of its project. Preferences and the evidence behind any entry are the
-- owner's alone. This function is the rule; change it here.
CREATE FUNCTION entry_read_by(reader text, owner text, kind text, project uuid, evidence boolean DEFAULT false)
RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT reader=owner OR (kind='decision' AND NOT evidence
        AND EXISTS(SELECT FROM members m WHERE m.project_id=project AND m.login=reader))
$$;

-- Whose entries work is given: those in force of the person it runs for, in
-- that project and their global preferences, while that person has access.
-- Nothing else decides it.
CREATE FUNCTION entries_given(person text, project uuid) RETURNS SETOF entries LANGUAGE sql STABLE AS $$
    SELECT e.* FROM entries e
    WHERE e.owner=person AND e.current AND (e.project_id=project OR (e.kind='preference' AND e.project_id IS NULL))
      AND EXISTS(SELECT FROM members m WHERE m.project_id=project AND m.login=person)
$$;

-- A stream and every stream it was split from. A split moves every card to
-- the substreams, so what was decided for the stream holds for each of them.
CREATE FUNCTION split_from(stream uuid) RETURNS SETOF uuid LANGUAGE sql STABLE AS $$
    WITH RECURSIVE up(id,parent,depth) AS (
        SELECT s.id,s.parent_id,0 FROM streams s WHERE s.id=stream
        UNION ALL
        SELECT s.id,s.parent_id,u.depth+1 FROM up u JOIN streams s ON s.id=u.parent WHERE u.depth<32
    )
    SELECT id FROM up
$$;

-- The decisions that hold for work in one stream, for the person it runs
-- for, each with its list: the stream's own, those related to it, and those
-- of the whole project. That is also their order of force. With no stream
-- only the whole project's hold. The decisions and related marks of a stream
-- it was split from are its own and its related ones too.
-- `counts`: it takes a place under the limit of that list. Not so for what a
-- stream has from one it was split from, nor for a long record that has not
-- had its pass: neither leaves to make room.
CREATE FUNCTION decisions_for(person text, project uuid, stream uuid)
RETURNS TABLE(id uuid, list text, counts boolean) LANGUAGE sql STABLE AS $$
    SELECT e.id,l.list,e.distil IS DISTINCT FROM 'waits' AND CASE l.list
            WHEN 'stream' THEN e.stream_id=stream
            WHEN 'related' THEN EXISTS(SELECT FROM decision_related r
                WHERE r.decision_id=e.id AND r.stream_id=stream AND r.removed_by IS NULL)
            ELSE true END
    FROM entries_given(person,project) e
    CROSS JOIN LATERAL (SELECT CASE
        WHEN e.stream_id IS NULL THEN 'project'
        WHEN e.stream_id IN (SELECT split_from(stream)) THEN 'stream'
        WHEN EXISTS(SELECT FROM decision_related r WHERE r.decision_id=e.id AND r.removed_by IS NULL
            AND r.stream_id IN (SELECT split_from(stream))) THEN 'related' END AS list) l
    WHERE e.kind='decision' AND l.list IS NOT NULL
$$;

-- The turns a person started: those they sent. Not a unit of a sprint the
-- host launched in a chat of theirs, a turn a role's message woke or the
-- follow-up of a background job. A receipt that was held shows under the
-- reply of the next such turn, and a pass counts these turns. This is the one
-- place that says which they are.
CREATE VIEW own_turns AS
    SELECT t.* FROM runs t
    WHERE NOT t.sprint_launched AND t.role_message IS NULL AND t.job_parent IS NULL
      AND EXISTS(SELECT FROM run_requests q WHERE q.run_id=t.id);

-- The entry an old reference stands for now: the end of its "replaced by".
CREATE FUNCTION entry_now(entry uuid) RETURNS uuid LANGUAGE sql STABLE AS $$
    WITH RECURSIVE chain(id,next,depth) AS (
        SELECT e.id,e.replaced_by,0 FROM entries e WHERE e.id=entry
        UNION ALL
        SELECT e.id,e.replaced_by,c.depth+1 FROM chain c JOIN entries e ON e.id=c.next WHERE c.depth<64
    )
    SELECT id FROM chain ORDER BY depth DESC LIMIT 1
$$;

CREATE FUNCTION stream_reference(stream uuid) RETURNS jsonb LANGUAGE sql STABLE STRICT AS $$
    SELECT jsonb_build_object('id',s.id,'number',n.number,'name',s.name)
    FROM streams s JOIN stream_numbers n ON n.stream_id=s.id WHERE s.id=stream
$$;

-- Who decided is the owner.
CREATE OR REPLACE FUNCTION decision_by(d decisions, sole text, owner text) RETURNS text LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN NOT EXISTS(SELECT FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id
            WHERE l.kind='decision' AND l.id=d.id AND i.undone_at IS NULL)
        THEN credit(coalesce(d.accepted_by,d.author),NULL,sole,owner)||' '||to_char(d.created_at AT TIME ZONE 'UTC','YYYY-MM-DD') END
$$;

-- The one limit: how many entries each list holds. Every list reads it.
ALTER TABLE decision_settings
    ADD COLUMN entry_limit integer NOT NULL DEFAULT 20 CHECK (entry_limit BETWEEN 5 AND 50);

-- The background pass on an entry. A row is written when an entry is filed,
-- when its owner edits it, at upgrade, and for each line a long record was
-- distilled into; the worker takes and finishes it. When a row is ready is
-- worked out from these times and from the turns. The open rows of one
-- person's decisions in one project are one queue, those of one person's
-- preferences another: one job at a time in each. A long record that waits
-- for its pass has no row here: that is its state (`decisions.distil`).
CREATE TABLE entry_jobs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    owner text NOT NULL REFERENCES operators ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('decision','preference')),
    entry_id uuid NOT NULL,
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    why text NOT NULL CHECK (why IN ('filed','edited','upgrade','distilled')),
    -- An edit that left the text as it was is only ranked again.
    text_changed boolean NOT NULL DEFAULT true,
    -- Ask for the stream: a decision filed in a chat without a card, or on
    -- a card without a stream, is in force for the whole project, and the
    -- pass asks which stream it belongs to, if any.
    unplaced boolean NOT NULL DEFAULT false,
    -- The turn and the chat it was filed in.
    run_id uuid REFERENCES runs ON DELETE SET NULL,
    conversation_id uuid REFERENCES conversations ON DELETE SET NULL,
    queued_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    started_at timestamptz,
    finished_at timestamptz,
    ended text CHECK (ended ~ '^[a-z_]{1,24}$'),
    CHECK ((finished_at IS NULL) = (ended IS NULL))
);
CREATE UNIQUE INDEX one_open_job ON entry_jobs(entry_id) WHERE finished_at IS NULL;
CREATE INDEX open_jobs ON entry_jobs(owner,kind,project_id,queued_at) WHERE finished_at IS NULL;
-- What a chat filed since it was last told what changed.
CREATE INDEX entry_jobs_chat ON entry_jobs(conversation_id,queued_at);

INSERT INTO entry_jobs(owner,kind,entry_id,project_id,why,unplaced,run_id,conversation_id,queued_at)
SELECT d.author,'decision',d.id,d.project_id,'upgrade',d.stream_id IS NULL,r.id,r.conversation_id,d.created_at
FROM put_in_force p JOIN decisions d ON d.id=p.id
LEFT JOIN runs r ON r.id=(d.sources->0->>'run')::uuid
WHERE p.memory ORDER BY d.created_at,d.id;

-- What the engine did to a person's entries, one row for each action, for
-- the person to ignore, view, edit or undo. It holds references only: the
-- text is read from the entries when the receipt is shown.
CREATE TABLE entry_receipts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    owner text NOT NULL REFERENCES operators ON DELETE CASCADE,
    -- None for a global preference.
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    job_id uuid REFERENCES entry_jobs ON DELETE SET NULL,
    -- The chat the entry was filed in. Held: the pass ran with no turn
    -- following, so it shows under the reply of the person's next turn.
    conversation_id uuid REFERENCES conversations ON DELETE SET NULL,
    held boolean NOT NULL DEFAULT false,
    action text NOT NULL CHECK (action IN
        ('reworded','combined','replaced','repeat','widened','placed','related','distilled','left','mark')),
    -- The entry the action is about, and the others it touched.
    entry_id uuid NOT NULL,
    others uuid[] NOT NULL DEFAULT '{}',
    -- What Undo needs beside them: a stream, card links, a mark, a limit.
    -- Never text.
    detail jsonb NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    undone_at timestamptz
);
CREATE INDEX entry_receipts_owner ON entry_receipts(owner,created_at DESC);
-- The latest action on one entry, and whether it once left a list.
CREATE INDEX entry_receipts_entry ON entry_receipts(entry_id,created_at DESC);

-- What shows that the engine is getting it wrong. Numbers, codes and
-- identifiers only: no column here can hold a line or a message. Its codes
-- are the types at the top of this file.
CREATE TABLE entry_log (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at timestamptz NOT NULL DEFAULT clock_timestamp(),
    owner text NOT NULL REFERENCES operators ON DELETE CASCADE,
    project_id uuid REFERENCES projects ON DELETE CASCADE,
    stream_id uuid,
    preference boolean NOT NULL,
    job_id uuid,
    entry_id uuid,
    event entry_event NOT NULL,
    -- The engine's action, or the one a person's change answers.
    action entry_action,
    -- Why something was left as it was.
    reason entry_reason,
    -- From the engine's writing, or from filing, to the person's change.
    since_seconds integer,
    after_turns smallint,
    cut boolean,
    requests smallint,
    writer_calls smallint
);
CREATE INDEX entry_log_owner ON entry_log(owner,at DESC);
-- What happened to one entry since a chat was last told.
CREATE INDEX entry_log_entry ON entry_log(entry_id,at);
-- Every score of every question, by the entry or stream it was asked about.
CREATE TABLE entry_log_scores (
    log_id bigint NOT NULL REFERENCES entry_log ON DELETE CASCADE,
    request smallint NOT NULL,
    attempt smallint NOT NULL DEFAULT 1,
    question entry_question NOT NULL,
    subject uuid,
    score real NOT NULL CHECK (score BETWEEN 0 AND 1)
);
CREATE INDEX entry_log_scores_row ON entry_log_scores(log_id);
