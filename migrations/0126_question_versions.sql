-- An answer belongs to the question as it was shown. The number counts up
-- whenever an agent rewrites an open question or its choices, whoever does
-- it, and an answer names the one it was given to (src/questions/person.rs).
ALTER TABLE questions ADD COLUMN version integer NOT NULL DEFAULT 1;

CREATE FUNCTION next_question_version() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.version := OLD.version+1;
    RETURN NEW;
END $$;
CREATE TRIGGER question_version BEFORE UPDATE ON questions FOR EACH ROW
    WHEN ((OLD.topic,OLD.body,OLD.options) IS DISTINCT FROM (NEW.topic,NEW.body,NEW.options))
    EXECUTE FUNCTION next_question_version();

-- Changed in place, so what a neighbouring migration did stays.
DO $$
DECLARE
    body text := pg_get_functiondef('asked_item(questions)'::regprocedure);
    number text := '''number'',q.number,';
BEGIN
    IF position(number IN body)=0 THEN
        RAISE EXCEPTION 'asked_item is no longer what this migration expects';
    END IF;
    EXECUTE replace(body,number,number||'''version'',q.version,');
END $$;
