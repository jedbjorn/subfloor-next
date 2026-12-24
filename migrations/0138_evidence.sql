-- Evidence: what shows that a feature does what its spec says. Measurements
-- stay for good as short Markdown. Media, the files of work on a feature,
-- stay while the work goes on and go seven days after its spec freezes,
-- unless a person moves them first.

CREATE TABLE measurements (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL,
    feature_id uuid NOT NULL,
    spec_id uuid REFERENCES documents ON DELETE SET NULL,
    number integer NOT NULL CHECK (number > 0),
    title text NOT NULL CHECK (title <> '' AND octet_length(title) <= 240),
    body text NOT NULL CHECK (body <> '' AND octet_length(body) <= 4096),
    commit_id text CHECK (octet_length(commit_id) <= 100),
    machine text CHECK (octet_length(machine) <= 160),
    repeat_how text CHECK (octet_length(repeat_how) <= 1024),
    source text CHECK (octet_length(source) <= 400),
    measured_on date NOT NULL,
    added_by text NOT NULL,
    added_via text NOT NULL,
    added_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id, number),
    FOREIGN KEY (project_id, feature_id) REFERENCES features(project_id, id) ON DELETE CASCADE
);
CREATE INDEX feature_measurements ON measurements(feature_id, number);

-- A measurement an agent adds shows on its turn, like other records.
ALTER TABLE run_record_writes DROP CONSTRAINT run_record_writes_kind_check,
    ADD CONSTRAINT run_record_writes_kind_check
    CHECK (kind IN ('flag','feature','document','decision','rule','measurement'));

-- While the work goes on a file's expiry is 'infinity'; once its seven days
-- run it is a time, so everything that reads expires_at holds as it is. A
-- moved file is gone from here like an expired one, and says where it went.
ALTER TABLE outputs
    ADD COLUMN evidence boolean NOT NULL DEFAULT false,
    ADD COLUMN moved_to text,
    ADD CONSTRAINT outputs_evidence CHECK (NOT evidence OR kept_at IS NULL),
    ADD CONSTRAINT outputs_moved CHECK (moved_to IS NULL OR (evidence AND bytes IS NULL));

-- A feature whose seven days run. Not a column on features: undo of a v1
-- transfer compares every column of a card.
CREATE TABLE evidence_countdowns (
    feature_id uuid PRIMARY KEY REFERENCES features ON DELETE CASCADE,
    started_at timestamptz NOT NULL DEFAULT now()
);

CREATE FUNCTION evidence_start(feature uuid) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO evidence_countdowns(feature_id) VALUES(feature) ON CONFLICT DO NOTHING;
    UPDATE outputs o SET expires_at=now()+interval '7 days' FROM runs r
    WHERE r.id=o.run_id AND r.feature_id=feature AND o.evidence AND o.expires_at='infinity';
END $$;

-- What is already gone stays gone.
CREATE FUNCTION evidence_hold(feature uuid) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM evidence_countdowns WHERE feature_id=feature;
    UPDATE outputs o SET expires_at='infinity' FROM runs r
    WHERE r.id=o.run_id AND r.feature_id=feature AND o.evidence AND o.bytes IS NOT NULL
        AND o.expires_at>clock_timestamp();
END $$;

-- The seven days start when the feature's sprint freezes its spec. A spec
-- that arrives frozen by an import, or was frozen by hand, starts nothing.
CREATE FUNCTION evidence_frozen() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM evidence_start(feature_id) FROM runs WHERE id=NEW.run_id AND feature_id IS NOT NULL;
    RETURN NULL;
END $$;
CREATE TRIGGER evidence_frozen AFTER INSERT ON delivery_documents
    FOR EACH ROW EXECUTE FUNCTION evidence_frozen();

-- Or when the card is marked shipped or retired. A card reopened before the
-- files went holds them again.
CREATE FUNCTION evidence_card() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.status IN ('shipped','retired') AND OLD.status NOT IN ('shipped','retired') THEN
        PERFORM evidence_start(NEW.id);
    ELSIF OLD.status IN ('shipped','retired') AND NEW.status NOT IN ('shipped','retired') THEN
        PERFORM evidence_hold(NEW.id);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER evidence_card AFTER UPDATE OF status ON features
    FOR EACH ROW EXECUTE FUNCTION evidence_card();

-- New work on an open card holds its files again, until it freezes a spec or
-- the card closes. A job's follow-up is not new work.
CREATE FUNCTION evidence_work() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM evidence_hold(id) FROM features WHERE id=NEW.feature_id AND status NOT IN ('shipped','retired');
    RETURN NULL;
END $$;
CREATE TRIGGER evidence_work AFTER INSERT ON runs
    FOR EACH ROW WHEN (NEW.feature_id IS NOT NULL AND NEW.kind IN ('build','sprint') AND NEW.job_parent IS NULL)
    EXECUTE FUNCTION evidence_work();

-- The files of a sprint, mini-sprint or Build on a feature are its evidence.
-- Added after the seven days began, a file has seven days of its own.
CREATE FUNCTION evidence_file() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE feature uuid;
BEGIN
    SELECT feature_id INTO feature FROM runs WHERE id=NEW.run_id AND kind IN ('build','sprint');
    IF feature IS NOT NULL THEN
        NEW.evidence := true;
        NEW.expires_at := CASE WHEN EXISTS(SELECT FROM evidence_countdowns WHERE feature_id=feature)
                OR EXISTS(SELECT FROM features WHERE id=feature AND status IN ('shipped','retired'))
            THEN now()+interval '7 days' ELSE 'infinity' END;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER evidence_file BEFORE INSERT ON outputs
    FOR EACH ROW EXECUTE FUNCTION evidence_file();

-- Evidence has no Keep, and a held file has no date to show.
CREATE OR REPLACE FUNCTION output_info(id uuid, name text, kind text, expires_at timestamptz,
    kept_at timestamptz, drive_round integer, size integer, finished boolean)
RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'id',id, 'name',name, 'kind',kind, 'url','/api/outputs/'||id,
        'expires_at',nullif(expires_at,'infinity'), 'kept_at',kept_at, 'drive_round',drive_round,
        'deadline_passed',expires_at<=statement_timestamp(), 'expired',NOT live,
        'size',CASE WHEN live THEN size ELSE 0 END,
        'evidence',file.evidence, 'moved_to',file.moved_to,
        'can_keep',live AND finished AND NOT file.evidence)
    FROM (SELECT size IS NOT NULL AND
        (kept_at IS NOT NULL OR expires_at>statement_timestamp()) AS live) availability,
        (SELECT o.evidence,o.moved_to FROM outputs o WHERE o.id=output_info.id) file
$$;

-- The upgrade. Files there before keep the expiry they have, but for those of
-- a feature still in work: they follow the new rule.
UPDATE outputs o SET evidence=true
FROM runs r JOIN features f ON f.id=r.feature_id
WHERE r.id=o.run_id AND r.kind IN ('build','sprint') AND f.status NOT IN ('shipped','retired')
    AND o.kept_at IS NULL AND o.bytes IS NOT NULL AND o.expires_at>now();

-- An open card whose spec froze after its last work already counts from then.
INSERT INTO evidence_countdowns(feature_id,started_at)
SELECT f.id,max(s.updated_at) FROM features f
JOIN runs r ON r.feature_id=f.id
JOIN delivery_documents d ON d.run_id=r.id
JOIN documents s ON s.id=d.spec_id
WHERE f.status NOT IN ('shipped','retired')
GROUP BY f.id
HAVING max(s.updated_at)>(SELECT max(w.created_at) FROM runs w
    WHERE w.feature_id=f.id AND w.kind IN ('build','sprint') AND w.job_parent IS NULL);

UPDATE outputs o SET expires_at=coalesce(c.started_at+interval '7 days','infinity')
FROM runs r LEFT JOIN evidence_countdowns c ON c.feature_id=r.feature_id
WHERE r.id=o.run_id AND o.evidence;
