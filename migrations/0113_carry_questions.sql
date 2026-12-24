-- Questions that were open before `sf_question` move to it. They have no
-- choices when the agent gave none, or more than four, which its text then
-- lists: the person writes the answer.
INSERT INTO questions(project_id,owner_login,role,conversation_id,run_id,feature_id,position,topic,body,options,created_at,changed_at)
SELECT c.project_id,c.owner_login,c.role,c.id,r.id,r.feature_id,
    row_number() OVER (PARTITION BY c.id ORDER BY q.created_at,f.n),
    coalesce(f.item->>'header',''),f.item->>'question'
        ||CASE WHEN jsonb_array_length(f.item->'options')>4 THEN E'\n'||(SELECT string_agg(E'\n- '||(o->>'label'),'' ORDER BY n)
            FROM jsonb_array_elements(f.item->'options') WITH ORDINALITY x(o,n)) ELSE '' END,
    CASE WHEN jsonb_array_length(f.item->'options')>4 THEN '[]' ELSE coalesce(f.item->'options','[]') END,q.created_at,now()
FROM run_questions q JOIN runs r ON r.id=q.run_id JOIN conversations c ON c.id=r.conversation_id
CROSS JOIN LATERAL jsonb_array_elements(q.fields) WITH ORDINALITY f(item,n)
WHERE q.closed_at IS NULL AND q.status='pending' AND q.fields#>>'{0,header}' IS DISTINCT FROM 'Command'
  AND r.status IN ('queued','running','blocked') AND btrim(coalesce(f.item->>'question',''))<>'';
UPDATE run_questions SET status='interrupted',closed_at=clock_timestamp()
    WHERE closed_at IS NULL AND fields#>>'{0,header}' IS DISTINCT FROM 'Command';

-- A chat whose last reply ended in "Question for you:". Reviewed work and a
-- stopped command keep their own checkpoint.
WITH moved AS (
    SELECT r.id,c.id AS chat,c.project_id,c.owner_login,c.role,r.feature_id,r.question,r.finished_at
    FROM check_in i JOIN runs r ON r.id=i.id JOIN conversations c ON c.id=r.conversation_id
    WHERE r.status='blocked' AND r.question IS NOT NULL AND NOT r.question_set_aside AND r.delivery IS NULL
      AND r.resume_at IS NULL AND NOT r.reserve_held
      AND NOT EXISTS(SELECT FROM run_questions q WHERE q.run_id=r.id AND q.fields#>>'{0,header}'='Command'
          AND starts_with(q.fields#>>'{0,question}',rtrim(r.question,'…')))
), carried AS (
    INSERT INTO questions(project_id,owner_login,role,conversation_id,run_id,feature_id,position,body,created_at,changed_at)
    SELECT project_id,owner_login,role,chat,id,feature_id,
        1+coalesce((SELECT max(position) FROM questions q WHERE q.conversation_id=chat),0),question,coalesce(finished_at,now()),now()
    FROM moved RETURNING run_id
)
UPDATE runs SET question_set_aside=true WHERE id IN (SELECT run_id FROM carried);
